//! The binfab writer, the inverse of the doc §4.5 reader ([`super::parse_sections`]) and of the
//! delta reader ([`super::parse_sections_delta`]).
//!
//! Every varint is written in its shortest form, the only form the reader accepts, and every other
//! choice the reader meets is kept in the tree: element types, the header varints `X` and `X2`,
//! multi-section elements, pointer payloads, the framing of embedded entities and a delta's counts
//! and ops. So a complete document is written back byte for byte:
//! `encode_document(&parse_sections(x)) == x`, and the same for `parse_sections_delta`.
//!
//! The writer trusts the tree. Elements must have the type their composite names
//! ([`Value::element`]), a [`Value::Sections`] belongs in a vector or map only, and its sections
//! after the first must not start with the token that follows the element (the next index token,
//! key token, `01`, or the terminator; in a delta any key token or op), or it reads back
//! differently. A delta's indices must rise below its count, and its forms read back only through
//! the delta reader.

use super::entity::write_entity;
use super::tree::{Document, Field, Object, Pointer, Value, index_token};
use super::{COMPOSITE_TERMINATOR, END, KEYED_ENTRY, KEYED_TERMINATOR};
use crate::varint::{write_uleb, zigzag};

/// Writes the sections of a document, each closed by END. A document that stopped early is written
/// as far as it was read, so it does not give its input back.
pub fn encode_document(doc: &Document<'_>) -> Vec<u8> {
    encode_sections(&doc.sections)
}

/// Writes objects one after another, each closed by END: a header-less binfab or a component body.
pub fn encode_sections(sections: &[Object<'_>]) -> Vec<u8> {
    let mut out = Vec::new();
    for section in sections {
        encode_object(section, &mut out);
    }
    out
}

/// Appends an object: its fields, then END.
pub fn encode_object(object: &Object<'_>, out: &mut Vec<u8>) {
    for field in &object.fields {
        encode_field(field, out);
    }
    write_uleb(END, out);
}

/// Appends a field: its token, then its value.
pub fn encode_field(field: &Field<'_>, out: &mut Vec<u8>) {
    write_uleb(field.value.element().token(field.number), out);
    encode_value(&field.value, out);
}

/// Appends a value as it follows its token, or its element tag when it is an element: a scalar's
/// bytes, an object's fields and END, a composite's header, elements and terminator.
pub fn encode_value(value: &Value<'_>, out: &mut Vec<u8>) {
    match value {
        Value::Varint(v) => write_uleb(*v, out),
        Value::Signed(v) => write_uleb(zigzag(*v), out),
        Value::Fixed32(bits) => out.extend_from_slice(&bits.to_le_bytes()),
        Value::Fixed64(bits) => out.extend_from_slice(&bits.to_le_bytes()),
        Value::Bytes(bytes) => write_bytes(bytes, out),
        Value::FixedArray { items, element } => {
            write_uleb(element.token(items.len() as u64), out);
            for item in items {
                encode_value(item, out);
            }
        }
        Value::Tagged { class_id, object } => {
            write_uleb(*class_id, out);
            encode_object(object, out);
        }
        Value::Object(object) => encode_object(object, out),
        Value::Sections(sections) => {
            for section in sections {
                encode_object(section, out);
            }
        }
        Value::Vector {
            items,
            element,
            header_extra,
        } => {
            write_uleb(element.token(items.len() as u64), out);
            write_uleb(*header_extra, out);
            for (i, item) in items.iter().enumerate() {
                write_uleb(index_token(i as u64), out);
                encode_value(item, out);
            }
            write_uleb(COMPOSITE_TERMINATOR, out);
        }
        Value::Map {
            entries,
            element,
            header_extra,
        } => {
            write_uleb(element.token(entries.len() as u64), out);
            write_uleb(*header_extra, out);
            for (key, value) in entries {
                write_uleb((key << 4) | 2, out);
                encode_value(value, out);
            }
            write_uleb(COMPOSITE_TERMINATOR, out);
        }
        Value::Pointer(pointer) => write_pointer(pointer, out),
        Value::IntMap {
            entries,
            element,
            header_extra,
        } => {
            write_uleb(element.token(entries.len() as u64), out);
            for extra in header_extra {
                write_uleb(*extra, out);
            }
            for (key, value) in entries {
                write_uleb(KEYED_ENTRY, out);
                write_uleb(*key, out);
                encode_value(value, out);
            }
            for token in KEYED_TERMINATOR {
                write_uleb(token, out);
            }
        }
        Value::StringMap {
            entries,
            element,
            header_extra,
        } => {
            write_uleb(element.token(entries.len() as u64), out);
            for extra in header_extra {
                write_uleb(*extra, out);
            }
            for (key, value) in entries {
                write_uleb(KEYED_ENTRY, out);
                write_bytes(key, out);
                encode_value(value, out);
            }
            for token in KEYED_TERMINATOR {
                write_uleb(token, out);
            }
        }
        Value::VectorDelta {
            count,
            reset,
            entries,
            element,
        } => {
            write_uleb(element.token(*count), out);
            if let Some(reset) = reset {
                write_uleb(reset << 4, out);
            }
            for (index, item) in entries {
                write_uleb(index_token(*index), out);
                encode_value(item, out);
            }
            write_uleb(COMPOSITE_TERMINATOR, out);
        }
        Value::MapDelta {
            count,
            entries,
            element,
        } => {
            write_uleb(element.token(*count), out);
            for (key, entry) in entries {
                // The zigzag of `(key << 3) | op`.
                write_uleb((key << 4) | (u64::from(entry.op()) << 1), out);
                if let Some(value) = entry.value() {
                    encode_value(value, out);
                }
            }
            write_uleb(COMPOSITE_TERMINATOR, out);
        }
        Value::IntMapDelta {
            count,
            entries,
            element,
        } => {
            write_uleb(element.token(*count), out);
            for (key, entry) in entries {
                write_uleb(u64::from(entry.op()), out);
                write_uleb(*key, out);
                if let Some(value) = entry.value() {
                    encode_value(value, out);
                }
            }
            for token in KEYED_TERMINATOR {
                write_uleb(token, out);
            }
        }
        Value::StringMapDelta {
            count,
            entries,
            element,
        } => {
            write_uleb(element.token(*count), out);
            for (key, entry) in entries {
                write_uleb(u64::from(entry.op()), out);
                write_bytes(key, out);
                if let Some(value) = entry.value() {
                    encode_value(value, out);
                }
            }
            for token in KEYED_TERMINATOR {
                write_uleb(token, out);
            }
        }
    }
}

fn write_bytes(bytes: &[u8], out: &mut Vec<u8>) {
    write_uleb(bytes.len() as u64, out);
    out.extend_from_slice(bytes);
}

/// A kind-5 value: the payload's length, then the payload.
fn write_pointer(pointer: &Pointer<'_>, out: &mut Vec<u8>) {
    match pointer {
        Pointer::Null => write_bytes(&Pointer::NULL, out),
        Pointer::Entity(entity) => {
            write_uleb((Pointer::ENTITY.len() + entity.encoded_len()) as u64, out);
            out.extend_from_slice(&Pointer::ENTITY);
            write_entity(entity, out);
        }
        Pointer::Other(payload) => write_bytes(payload, out),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binfab::testing::{field, object};
    use crate::binfab::{DeltaEntry, Element, Entity, parse_sections, parse_sections_delta};

    fn round_trip(data: &[u8]) -> Document<'_> {
        let doc = parse_sections(data);
        assert!(doc.is_complete(), "{doc}");
        assert_eq!(encode_document(&doc), data);
        doc
    }

    #[test]
    fn each_composite_kind_round_trips() {
        let entity = Entity {
            kind: 0x36,
            id: 640_326,
            components: vec![(0, &b"\x08\x05items\x1e"[..]), (0x62, &b"\x1e"[..])],
        };
        let inner_vector = Value::Vector {
            items: vec![Value::Fixed32(1.5f32.to_bits()), Value::Fixed32(0)],
            element: Element::Scalar(4),
            header_extra: 0,
        };
        let root = object(vec![
            field(0, Value::Varint(300)),
            field(1, Value::Signed(-70_000)),
            field(2, Value::Fixed64(f64::MAX.to_bits())),
            field(3, Value::Bytes(b"$prefabs_made_up_name")),
            field(
                4,
                Value::FixedArray {
                    items: vec![],
                    element: Element::Scalar(4),
                },
            ),
            field(
                5,
                Value::Tagged {
                    class_id: 0x1234,
                    object: object(vec![field(0, Value::Bytes(b""))]),
                },
            ),
            // A vector of objects, one written in two sections; a map of vectors.
            field(
                6,
                Value::Vector {
                    items: vec![
                        Value::Object(object(vec![field(0, Value::Varint(1))])),
                        Value::Sections(vec![
                            object(vec![field(0, Value::Varint(2))]),
                            object(vec![field(9, Value::Varint(3))]),
                            object(vec![]),
                        ]),
                    ],
                    element: Element::Composite(2),
                    header_extra: 17,
                },
            ),
            field(
                7,
                Value::Map {
                    entries: vec![(1, inner_vector.clone()), (1000, inner_vector)],
                    element: Element::Composite(3),
                    header_extra: 0,
                },
            ),
            // Slots of pointers: null, an embedded entity, another payload.
            field(
                8,
                Value::Vector {
                    items: vec![
                        Value::Pointer(Pointer::Null),
                        Value::Pointer(Pointer::Entity(entity)),
                        Value::Pointer(Pointer::Other(b"\x00\x05items\x02")),
                    ],
                    element: Element::Composite(5),
                    header_extra: 0,
                },
            ),
            // An int map of string maps, nested, and an empty int map.
            field(
                300,
                Value::IntMap {
                    entries: vec![(
                        7,
                        Value::Object(object(vec![field(
                            0,
                            Value::StringMap {
                                entries: vec![
                                    (b"made_up_key", Value::Object(object(vec![]))),
                                    (
                                        b"",
                                        Value::Sections(vec![
                                            object(vec![field(2, Value::Varint(0))]),
                                            object(vec![field(3, Value::Varint(1))]),
                                        ]),
                                    ),
                                ],
                                element: Element::Composite(2),
                                header_extra: [0, 0],
                            },
                        )])),
                    )],
                    element: Element::Composite(2),
                    header_extra: [0, 5],
                },
            ),
            field(
                301,
                Value::IntMap {
                    entries: vec![],
                    element: Element::Composite(2),
                    header_extra: [0, 0],
                },
            ),
        ]);
        let doc = Document {
            sections: vec![root, object(vec![])],
            failure: None,
        };
        let bytes = encode_document(&doc);
        let again = round_trip(&bytes);
        assert_eq!(again, doc);
        // The pointer framing: `5E 01 00` for null.
        let null = encode_sections(&[object(vec![field(0, Value::Pointer(Pointer::Null))])]);
        assert_eq!(null, [0x5E, 0x01, 0x00, 0x1E]);
        // The empty kind-6 and kind-7 forms are `2E 00 00 04 00` (doc §4.5).
        let empty = encode_sections(&[object(vec![field(
            0,
            Value::StringMap {
                entries: vec![],
                element: Element::Composite(2),
                header_extra: [0, 0],
            },
        )])]);
        assert_eq!(empty, [0x7E, 0x2E, 0x00, 0x00, 0x04, 0x00, 0x1E]);
    }

    #[test]
    fn encode_value_writes_the_bytes_after_the_token() {
        let mut out = Vec::new();
        encode_value(&Value::Varint(0), &mut out);
        encode_value(&Value::Signed(-1), &mut out);
        encode_value(&Value::Bytes(b"ab"), &mut out);
        encode_value(&Value::Object(Object::default()), &mut out);
        assert_eq!(out, [0x00, 0x01, 0x02, b'a', b'b', 0x1E]);
    }

    /// A small xorshift generator for made-up trees and bytes. With `.1` set, half the containers
    /// are deltas and the others are whole with no header varints, which a delta could start with.
    struct Gen(u64, bool);

    /// Byte strings for wire-8 values, string keys and bodies: empty, short, and one that needs a
    /// two-byte length.
    const STRINGS: &[&[u8]] = &[b"", b"x", b"abilities/npc/made_up_swipe", &[0x80; 130]];

    const GEN_DEPTH: usize = 4;

    impl Gen {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }

        /// A number of any width.
        fn number(&mut self) -> u64 {
            let shift = self.below(64);
            self.next() >> shift
        }

        fn string(&mut self) -> &'static [u8] {
            STRINGS[self.below(STRINGS.len() as u64) as usize]
        }

        fn element(&mut self, depth: usize) -> Element {
            const LEAVES: [u8; 5] = [0x0, 0x2, 0x4, 0x6, 0x8];
            if depth >= GEN_DEPTH || self.below(3) > 0 {
                return Element::Scalar(LEAVES[self.below(5) as usize]);
            }
            match self.below(8) {
                0 => Element::Scalar(0xA),
                1 => Element::Scalar(0xC),
                k => Element::Composite(k as u8),
            }
        }

        fn object(&mut self, depth: usize) -> Object<'static> {
            let fields = (0..self.below(4))
                .map(|_| {
                    let element = self.element(depth);
                    field(self.below(300), self.value(element, depth, false))
                })
                .collect();
            object(fields)
        }

        /// A value of this type; `listed` for an element of a vector or map, which may be written
        /// in several sections.
        fn value(&mut self, element: Element, depth: usize, listed: bool) -> Value<'static> {
            let depth = depth + 1;
            match element {
                Element::Scalar(0x0) => Value::Varint(self.number()),
                Element::Scalar(0x2) => Value::Signed(self.number() as i64),
                Element::Scalar(0x4) => Value::Fixed32(self.next() as u32),
                Element::Scalar(0x6) => Value::Fixed64(self.next()),
                Element::Scalar(0x8) => Value::Bytes(self.string()),
                Element::Scalar(0xA) => Value::Tagged {
                    class_id: self.number(),
                    object: self.object(depth),
                },
                Element::Scalar(_) => {
                    let element = self.element(depth);
                    let items = (0..self.below(4))
                        .map(|_| self.value(element, depth, false))
                        .collect();
                    Value::FixedArray { items, element }
                }
                Element::Composite(2) if listed && self.below(3) == 0 => {
                    // Later sections start with a varint field or are empty, so that no token
                    // that ends the element can be mistaken for them.
                    let mut sections = vec![self.object(depth)];
                    for _ in 0..1 + self.below(2) {
                        let mut section = self.object(depth);
                        if self.below(2) == 0 {
                            section.fields.clear();
                        } else {
                            section
                                .fields
                                .insert(0, field(self.below(300), Value::Varint(self.number())));
                        }
                        sections.push(section);
                    }
                    Value::Sections(sections)
                }
                Element::Composite(2) => Value::Object(self.object(depth)),
                Element::Composite(kind @ (3 | 4 | 6 | 7)) if self.1 => {
                    self.delta_container(kind, depth)
                }
                Element::Composite(3) => {
                    let element = self.element(depth);
                    Value::Vector {
                        items: (0..self.below(4))
                            .map(|_| self.value(element, depth, true))
                            .collect(),
                        element,
                        header_extra: self.below(2) * self.number(),
                    }
                }
                Element::Composite(4) => {
                    let element = self.element(depth);
                    Value::Map {
                        entries: (0..self.below(4))
                            .map(|_| (self.number() >> 4, self.value(element, depth, true)))
                            .collect(),
                        element,
                        header_extra: self.below(2) * self.number(),
                    }
                }
                Element::Composite(5) => Value::Pointer(match self.below(3) {
                    0 => Pointer::Null,
                    1 => Pointer::Entity(Entity {
                        kind: self.next() as u8,
                        id: self.number() as i64,
                        components: (0..self.below(4))
                            .map(|_| (self.number(), self.string()))
                            .collect(),
                    }),
                    _ => Pointer::Other(&b"\x02other"[..1 + self.below(6) as usize]),
                }),
                Element::Composite(6) => {
                    let element = self.element(depth);
                    Value::IntMap {
                        entries: (0..self.below(4))
                            .map(|_| (self.number(), self.value(element, depth, true)))
                            .collect(),
                        element,
                        header_extra: [self.below(2) * self.number(), self.below(2)],
                    }
                }
                Element::Composite(_) => {
                    let element = self.element(depth);
                    Value::StringMap {
                        entries: (0..self.below(4))
                            .map(|_| (self.string(), self.value(element, depth, true)))
                            .collect(),
                        element,
                        header_extra: [self.below(2), self.below(2) * self.number()],
                    }
                }
            }
        }

        /// A container of composite kind `kind` (3, 4, 6 or 7) for a delta: in delta form, or
        /// whole without header varints.
        fn delta_container(&mut self, kind: u8, depth: usize) -> Value<'static> {
            let element = self.element(depth);
            let whole = self.below(2) == 0;
            let n = self.below(4);
            match (kind, whole) {
                (3, true) => Value::Vector {
                    items: (0..n).map(|_| self.value(element, depth, true)).collect(),
                    element,
                    header_extra: 0,
                },
                (3, false) => {
                    let mut next = 0;
                    let entries = (0..n)
                        .map(|_| {
                            let index = next + self.below(3);
                            next = index + 1;
                            (index, self.value(element, depth, true))
                        })
                        .collect();
                    Value::VectorDelta {
                        count: next + self.below(3),
                        reset: None,
                        entries,
                        element,
                    }
                }
                (4, true) => Value::Map {
                    entries: (0..n)
                        .map(|_| (self.number() >> 4, self.value(element, depth, true)))
                        .collect(),
                    element,
                    header_extra: 0,
                },
                (4, false) => Value::MapDelta {
                    count: self.below(5),
                    entries: (0..n)
                        .map(|_| (self.number() >> 4, self.entry(element, depth)))
                        .collect(),
                    element,
                },
                (6, true) => Value::IntMap {
                    entries: (0..n)
                        .map(|_| (self.number(), self.value(element, depth, true)))
                        .collect(),
                    element,
                    header_extra: [0, 0],
                },
                (6, false) => Value::IntMapDelta {
                    count: self.below(5),
                    entries: (0..n)
                        .map(|_| (self.number(), self.entry(element, depth)))
                        .collect(),
                    element,
                },
                (_, true) => Value::StringMap {
                    entries: (0..n)
                        .map(|_| (self.string(), self.value(element, depth, true)))
                        .collect(),
                    element,
                    header_extra: [0, 0],
                },
                (_, false) => Value::StringMapDelta {
                    count: self.below(5),
                    entries: (0..n)
                        .map(|_| (self.string(), self.entry(element, depth)))
                        .collect(),
                    element,
                },
            }
        }

        /// A map delta's change of an entry of this type.
        fn entry(&mut self, element: Element, depth: usize) -> DeltaEntry<'static> {
            match self.below(3) {
                0 => DeltaEntry::Replace(self.value(element, depth, true)),
                1 => DeltaEntry::Update(self.value(element, depth, true)),
                _ => DeltaEntry::Remove,
            }
        }
    }

    /// The values a composite holds, deltas' included.
    fn children<'v, 'a>(value: &'v Value<'a>) -> Vec<&'v Value<'a>> {
        match value {
            Value::FixedArray { items, .. } | Value::Vector { items, .. } => items.iter().collect(),
            Value::Tagged { object, .. } | Value::Object(object) => {
                object.fields.iter().map(|f| &f.value).collect()
            }
            Value::Sections(sections) => sections
                .iter()
                .flat_map(|s| s.fields.iter().map(|f| &f.value))
                .collect(),
            Value::Map { entries, .. } | Value::IntMap { entries, .. } => {
                entries.iter().map(|(_, v)| v).collect()
            }
            Value::StringMap { entries, .. } => entries.iter().map(|(_, v)| v).collect(),
            Value::VectorDelta { entries, .. } => entries.iter().map(|(_, v)| v).collect(),
            Value::MapDelta { entries, .. } | Value::IntMapDelta { entries, .. } => {
                entries.iter().filter_map(|(_, e)| e.value()).collect()
            }
            Value::StringMapDelta { entries, .. } => {
                entries.iter().filter_map(|(_, e)| e.value()).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Whether a whole container under `value` has a header varint that a delta starts with, so
    /// that the delta reader reads it otherwise.
    fn starts_like_a_delta(value: &Value<'_>) -> bool {
        let own = match value {
            Value::Vector { header_extra, .. } => header_extra & 0xF == 4 || *header_extra == 8,
            Value::Map { header_extra, .. } => {
                matches!(header_extra & 0xF, 2 | 4 | 6) || *header_extra == 8
            }
            Value::IntMap { header_extra, .. } | Value::StringMap { header_extra, .. } => {
                (1..=4).contains(&header_extra[0])
            }
            _ => false,
        };
        own || children(value).into_iter().any(starts_like_a_delta)
    }

    /// Counts the values of a tree by kind, for nonempty composites only.
    fn tally(value: &Value<'_>, seen: &mut std::collections::BTreeMap<&'static str, usize>) {
        let mut add = |kind| *seen.entry(kind).or_default() += 1;
        let children: Vec<&Value<'_>> = match value {
            Value::FixedArray { items, .. } if !items.is_empty() => {
                add("fixed array");
                items.iter().collect()
            }
            Value::Tagged { object, .. } => {
                add("tagged");
                object.fields.iter().map(|f| &f.value).collect()
            }
            Value::Object(object) => object.fields.iter().map(|f| &f.value).collect(),
            Value::Sections(sections) => {
                add("sections");
                sections
                    .iter()
                    .flat_map(|s| s.fields.iter().map(|f| &f.value))
                    .collect()
            }
            Value::Vector { items, .. } if !items.is_empty() => {
                add("vector");
                items.iter().collect()
            }
            Value::Map { entries, .. } if !entries.is_empty() => {
                add("map");
                entries.iter().map(|(_, v)| v).collect()
            }
            Value::IntMap { entries, .. } if !entries.is_empty() => {
                add("int map");
                entries.iter().map(|(_, v)| v).collect()
            }
            Value::StringMap { entries, .. } if !entries.is_empty() => {
                add("string map");
                entries.iter().map(|(_, v)| v).collect()
            }
            Value::Pointer(Pointer::Null) => {
                add("null pointer");
                vec![]
            }
            Value::Pointer(Pointer::Entity(_)) => {
                add("entity pointer");
                vec![]
            }
            Value::Pointer(Pointer::Other(_)) => {
                add("other pointer");
                vec![]
            }
            _ => vec![],
        };
        for child in children {
            tally(child, seen);
        }
    }

    #[test]
    fn made_up_trees_round_trip() {
        let mut generator = Gen(0x0123_4567_89ab_cdef, false);
        let mut seen = std::collections::BTreeMap::new();
        let mut read_alike = 0;
        for _ in 0..2000 {
            let sections = (0..1 + generator.below(3))
                .map(|_| generator.object(0))
                .collect();
            let doc = Document {
                sections,
                failure: None,
            };
            let bytes = encode_document(&doc);
            assert_eq!(round_trip(&bytes), doc);
            for section in &doc.sections {
                tally(&Value::Object(section.clone()), &mut seen);
            }
            // The delta reader reads a whole body as the full reader does, unless a header
            // varint looks like the first token of a delta.
            let mut values = doc
                .sections
                .iter()
                .flat_map(|s| &s.fields)
                .map(|f| &f.value);
            if !values.any(starts_like_a_delta) {
                assert_eq!(parse_sections_delta(&bytes), doc);
                read_alike += 1;
            }
        }
        // Every kind occurs, nested and with entries.
        assert_eq!(seen.len(), 10, "{seen:?}");
        assert!(seen.values().all(|&n| n >= 20), "{seen:?}");
        assert!(read_alike >= 500, "{read_alike}");
    }

    #[test]
    fn made_up_deltas_round_trip() {
        let mut generator = Gen(0x5eed_0f0d_e17a_5eed, true);
        let mut seen = std::collections::BTreeMap::new();
        for _ in 0..2000 {
            let sections = (0..1 + generator.below(3))
                .map(|_| generator.object(0))
                .collect();
            let doc = Document {
                sections,
                failure: None,
            };
            let bytes = encode_document(&doc);
            let again = parse_sections_delta(&bytes);
            assert!(again.is_complete(), "{again}");
            assert_eq!(encode_document(&again), bytes);
            assert_eq!(again, doc);
            let mut stack: Vec<&Value<'_>> = doc
                .sections
                .iter()
                .flat_map(|s| &s.fields)
                .map(|f| &f.value)
                .collect();
            while let Some(value) = stack.pop() {
                let kind = match value {
                    Value::VectorDelta { entries, .. } if !entries.is_empty() => "vector",
                    Value::MapDelta { entries, .. } if !entries.is_empty() => "map",
                    Value::IntMapDelta { entries, .. } if !entries.is_empty() => "int map",
                    Value::StringMapDelta { entries, .. } if !entries.is_empty() => "string map",
                    _ => "",
                };
                *seen.entry(kind).or_insert(0) += 1;
                stack.extend(children(value));
            }
        }
        // Every delta form occurs with entries.
        seen.remove("");
        assert_eq!(seen.len(), 4, "{seen:?}");
        assert!(seen.values().all(|&n| n >= 20), "{seen:?}");
    }

    #[test]
    fn truncations_and_garbage_never_panic() {
        // Every prefix of made-up documents, and the same with one byte changed: the reader stops
        // inside the data, and whatever it reads completely is written back unchanged.
        let mut generator = Gen(0xfeed_f00d_dead_beef, false);
        let check = |data: &[u8]| {
            for doc in [parse_sections(data), parse_sections_delta(data)] {
                match doc.failure {
                    None => assert_eq!(encode_document(&doc), data),
                    Some(failure) => assert!(failure.offset <= data.len()),
                }
            }
        };
        for delta in [false, true] {
            generator.1 = delta;
            for _ in 0..200 {
                let doc = Document {
                    sections: vec![generator.object(0)],
                    failure: None,
                };
                let bytes = encode_document(&doc);
                for end in 0..bytes.len() {
                    check(&bytes[..end]);
                }
                let mut changed = bytes.clone();
                if !changed.is_empty() {
                    let at = generator.below(changed.len() as u64) as usize;
                    changed[at] = generator.next() as u8;
                    check(&changed);
                }
            }
        }
        // Random bytes biased towards grammar tokens.
        const ALPHABET: [u8; 16] = [
            0x00, 0x01, 0x04, 0x08, 0x1E, 0x2E, 0x3E, 0x4E, 0x5E, 0x6E, 0x7E, 0x0C, 0x0A, 0x14,
            0xAE, 0x36,
        ];
        for _ in 0..20_000 {
            let len = generator.below(48) as usize;
            let data: Vec<u8> = (0..len)
                .map(|_| {
                    let r = generator.next();
                    if r.is_multiple_of(3) {
                        r as u8
                    } else {
                        ALPHABET[(r >> 8) as usize % ALPHABET.len()]
                    }
                })
                .collect();
            check(&data);
        }
    }
}
