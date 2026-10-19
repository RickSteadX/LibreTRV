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
//!         t=E kind 3: vector = H X { uleb((i<<4)|4) value(elem) }*count 0x08
//!         t=E kind 4: map    = H X { key value(elem) }*count 0x08, key token = (k<<4)|2
//! H       = element tag: low nibble E: count = H>>7, element = composite of kind (H>>4)&7
//!                        otherwise:    count = H>>4, element type = H & 0xF
//! X       = uleb, 0 in all but one header of 103-455 (meaning unknown)
//! ```
//!
//! Elements take the full value rule for their type (a C element is a nested fixed array, an A
//! element a class-tagged object); composite elements are written without a token of their own. A
//! map's integer key lives in its key token. Composite kinds 5, 6 and 7 are not understood, and an
//! object written as several END-terminated sections cannot be told apart from its parent's next
//! token when it is a vector element; both stop the parse there (doc §4.5 "What is still unknown").

use std::fmt;
use std::ops::Range;

use thiserror::Error;

use super::{COMPOSITE_TERMINATOR, END, Token};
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
    FixedArray(Vec<Value<'a>>),
    /// Wire type A: a class id and an object (4 occurrences in 103-455; reading unconfirmed).
    Tagged {
        /// The class id.
        class_id: u64,
        /// The object.
        object: Object<'a>,
    },
    /// Composite kind 2.
    Object(Object<'a>),
    /// Composite kind 3.
    Vector {
        /// The elements.
        items: Vec<Value<'a>>,
        /// The header varint `X` (meaning unknown).
        header_extra: u64,
    },
    /// Composite kind 4, keyed by integers.
    Map {
        /// Key and value pairs, in file order.
        entries: Vec<(u64, Value<'a>)>,
        /// The header varint `X` (meaning unknown).
        header_extra: u64,
    },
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

    /// The elements of a vector or fixed array.
    pub fn as_items(&self) -> Option<&[Value<'a>]> {
        match self {
            Self::Vector { items, .. } | Self::FixedArray(items) => Some(items),
            _ => None,
        }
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
    /// A composite of a kind the grammar does not know (5, 6, 7; also 0 and 1 as a value).
    #[error("composite kind {0} is not understood")]
    CompositeKind(u8),
    /// A vector element token other than `(i << 4) | 4`.
    #[error("expected element token {expected:#x}, found {found:#x}")]
    IndexToken {
        /// The token for element `i`.
        expected: u64,
        /// The token read.
        found: u64,
    },
    /// Something other than `0x08` after the last element of a vector or map. `0x1E` here is the
    /// usual sign of a multi-section element.
    #[error("expected terminator 0x08, found {0:#x}")]
    Terminator(u64),
    /// A map key token whose low nibble is not 2.
    #[error("map key token {0:#x} is not an integer key")]
    MapKey(u64),
    /// A field or element type nibble outside the grammar (1, 3, 5, 7, 9, B, D, F).
    #[error("wire type {0:#x} outside the grammar")]
    WireType(u8),
    /// The data ends inside a token or value, or before an object's END.
    #[error("data ends inside a token, value or object")]
    Truncated,
    /// A varint longer than 64 bits.
    #[error("varint longer than 64 bits")]
    VarintTooLong,
    /// A length that runs past the end of the data.
    #[error("length {0} runs past the end")]
    LengthPastEnd(u64),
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
    let end = range.end.min(data.len());
    let mut parser = Parser {
        data,
        pos: range.start.min(end),
        end,
        depth: 0,
        failure: None,
    };
    let mut sections = Vec::new();
    while parser.ok() && parser.pos < parser.end {
        sections.push(parser.object());
    }
    Document {
        sections,
        failure: parser.failure,
    }
}

/// The element type from a tag `H`.
#[derive(Debug, Clone, Copy)]
enum Element {
    /// A bare value of this wire type.
    Scalar(u8),
    /// A composite of this kind, without a token of its own.
    Composite(u8),
}

fn element_tag(tag: u64) -> (u64, Element) {
    let nibble = (tag & 0xF) as u8;
    if nibble == 0xE {
        (tag >> 7, Element::Composite(((tag >> 4) & 7) as u8))
    } else {
        (tag >> 4, Element::Scalar(nibble))
    }
}

/// Recursive-descent reader. After the first failure every method returns at once and the partial
/// values built so far are kept.
struct Parser<'a> {
    data: &'a [u8],
    pos: usize,
    end: usize,
    depth: usize,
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

    fn uleb(&mut self) -> Option<u64> {
        let at = self.pos;
        let window = self.data.get(at..self.end).unwrap_or_default();
        match varint::read_uleb(window) {
            Ok((value, len)) => {
                self.pos += len;
                Some(value)
            }
            Err(err) => {
                let failure = Failure::from_varint(at, err);
                self.fail(failure.offset, failure.kind);
                None
            }
        }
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

    fn fixed_array(&mut self) -> Option<Value<'a>> {
        let tag_at = self.pos;
        let (count, element) = element_tag(self.uleb()?);
        let mut items = Vec::with_capacity(self.capacity(count));
        let mut i = 0;
        while i < count && self.ok() {
            if let Some(value) = self.element(tag_at, element) {
                items.push(value);
            }
            i += 1;
        }
        Some(Value::FixedArray(items))
    }

    fn tagged(&mut self) -> Option<Value<'a>> {
        let class_id = self.uleb()?;
        let object = self.object();
        Some(Value::Tagged { class_id, object })
    }

    fn vector(&mut self) -> Option<Value<'a>> {
        let tag_at = self.pos;
        let (count, element) = element_tag(self.uleb()?);
        let header_extra = self.uleb()?;
        let mut items = Vec::with_capacity(self.capacity(count));
        let mut i: u64 = 0;
        while i < count && self.ok() {
            let token_at = self.pos;
            let Some(token) = self.uleb() else { break };
            let expected = (i << 4) | 4;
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
            if let Some(value) = self.element(tag_at, element) {
                items.push(value);
            }
            i += 1;
        }
        self.terminator();
        Some(Value::Vector {
            items,
            header_extra,
        })
    }

    fn map(&mut self) -> Option<Value<'a>> {
        let tag_at = self.pos;
        let (count, element) = element_tag(self.uleb()?);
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
            if let Some(value) = self.element(tag_at, element) {
                entries.push((key >> 4, value));
            }
            i += 1;
        }
        self.terminator();
        Some(Value::Map {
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
    fn failures_keep_the_partial_tree() {
        // A vector of two objects whose first element has a second section: after its first END
        // the parser reads the section's field token 0x08 where element token 0x14 belongs.
        let data = [
            0x3E, 0xAE, 0x02, 0x00, 0x04, 0x08, 0x01, b'a', 0x1E, 0x08, 0x00, 0x1E, 0x08, 0x1E,
        ];
        let doc = parse_sections(&data);
        assert_eq!(
            doc.failure,
            Some(Failure {
                offset: 9,
                kind: FailureKind::IndexToken {
                    expected: 0x14,
                    found: 0x08
                }
            })
        );
        assert_eq!(doc.sections[0].items(0).map(<[Value<'_>]>::len), Some(1));

        // The last element with an empty second section: 1E where the terminator should be.
        let data = [0x3E, 0xAE, 0x01, 0x00, 0x04, 0x1E, 0x1E, 0x08, 0x1E];
        let doc = parse_sections(&data);
        assert_eq!(
            doc.failure.map(|f| (f.offset, f.kind)),
            Some((6, FailureKind::Terminator(0x1E)))
        );

        // Composite kinds 5, 6, 7 are not understood.
        for (token, kind) in [(0x5E, 5), (0x6E, 6), (0x7E, 7)] {
            let data = [0x00, 0x01, token, 0x2E, 0x00, 0x00, 0x04, 0x00, 0x1E];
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
        while let Some(Value::FixedArray(items)) = value {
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
        for _ in 0..5000 {
            let len = (next() % 64) as usize;
            // Bias towards grammar bytes so the parser goes deep.
            const ALPHABET: [u8; 12] = [
                0x00, 0x04, 0x08, 0x1E, 0x2E, 0x3E, 0x4E, 0x0C, 0x0A, 0x14, 0xAE, 0x80,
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
            let doc = parse_sections(&data);
            if let Some(failure) = doc.failure {
                assert!(failure.offset <= data.len());
            }
        }
    }
}
