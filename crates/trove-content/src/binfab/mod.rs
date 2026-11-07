// Ported from AallynReed/BetterTroveTools (P4), https://github.com/AallynReed/BetterTroveTools,
// commit 2f9e1a853dc3392aca22ee8a6c75b05c16f340fb, MIT License, Copyright (c) 2026-Present Aallyn Reed:
// utils/binfab_reader.py (content_start, the key layout field = key >> 4 / wire = key & 0xF, unzig,
// parse_flat) and utils/kiwi_blueprint/binfab.py. See THIRD_PARTY_NOTICES.md. The component framing and
// the composite grammar are not in P4: they are this project's own analysis of build 103-455
// (docs/research/p4-content-formats.md §4.4-§4.5, INFERRED with LOCAL coverage figures).

//! Binfab (`.binfab`): the client's serialized prefabs and data tables, a tag-length-value token
//! stream.
//!
//! A token `T` is a uleb. Its low nibble `t` is the wire type: 0 varint, 2 zigzag varint, 4 fixed32,
//! 6 fixed64, 8 length-prefixed bytes, C fixed array, A class-tagged object, E composite. For `t != E`
//! the field number is `T >> 4`; for `t == E` the composite kind is `(T >> 4) & 7` and the field
//! number `T >> 7`. `0x1E` (E, kind 1, field 0) ends an object section.
//!
//! Two file layouts exist (doc §4.4-§4.5):
//!
//! - Entity prefabs (34,824 of 44,625 binfabs in 103-455): `kind:u8 0x00 total_len:uleb` then
//!   components `comp_type:uleb body_len:uleb body`, each body a sequence of END-terminated sections.
//!   The framing is exact in every such file, so unknown components can be skipped.
//! - Header-less files (language tables, class files, the block palette, collection tables, ...):
//!   a sequence of END-terminated objects to the end of the file.
//!
//! The entity framing is the game's general one ([`parse_entity`], [`Entity`]): the own entity in
//! `WORLD_LOCAL_PLAYER_LOADED` field 2, other players, mobs, and the items embedded in kind-5
//! pointers use it with a nonzero id (docs/research/s1-gameplay-messages.md §12.2).
//!
//! Three readers, from structured to schema-free:
//!
//! - [`parse`], [`parse_sections`]: the doc §4.5 grammar with composite kinds 5 (pointer), 6 (int
//!   map) and 7 (string map) and multi-section elements, returning a value tree and the position of
//!   the first failure; the tree up to the failure is kept. 272,015 of 272,018 component bodies and
//!   9,793 of 9,801 header-less files of 103-455 parse to the end (doc §4.5). [`encode_document`]
//!   and [`encode_value`] write a tree back; a complete document gives its input back byte for byte.
//!   [`parse_sections_delta`] reads the same grammar with the delta forms of updates and spawns,
//!   the containers that change in part (docs/research/protocol-map/encoding.md §3.1).
//! - [`tokens`], [`flat_walk`]: P4's flat reading, which treats composites as payload-less markers
//!   and reaches the end of only 1,250 files; kept for diagnostics and the census.
//! - [`harvest_strings`]: the census's desync-proof scan for length-prefixed strings.

mod delta;
mod entity;
mod flat;
mod harvest;
mod tree;
mod write;

pub use delta::{
    DeltaPointer, DeltaWalk, ElementSpan, KEYED_REMOVE, PointerSpan, delta_pointers,
    read_delta_pointer, remove_spans, replace_pointers,
};
pub use entity::{Entity, assemble_entity, parse_entity};
pub use flat::{FlatStop, FlatToken, FlatValue, FlatWalk, Tokens, flat_walk, tokens};
pub use harvest::{HarvestedString, StringKey, harvest_strings, harvest_strings_from};
pub use tree::{
    DeltaEntry, Document, Element, Failure, FailureKind, Field, MAX_DEPTH, Object, Pointer, Value,
    parse_sections, parse_sections_delta, parse_sections_in, parse_table,
};
pub use write::{encode_document, encode_field, encode_object, encode_sections, encode_value};

use std::fmt;

use crate::varint;

/// The token that ends an object section: wire type E, kind 1, field 0.
pub const END: u64 = 0x1E;

/// The token that ends a vector or a kind-4 map.
pub const COMPOSITE_TERMINATOR: u64 = 0x08;

/// The token before each entry of a kind-6 or kind-7 map.
pub const KEYED_ENTRY: u64 = 0x01;

/// The two tokens that end a kind-6 or kind-7 map.
pub const KEYED_TERMINATOR: [u64; 2] = [0x04, 0x00];

/// A decoded token `T`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Token(pub u64);

impl Token {
    /// The wire type: the low nibble.
    pub fn wire(self) -> u8 {
        (self.0 & 0xF) as u8
    }

    /// Whether the wire type is E (a composite or END).
    pub fn is_composite(self) -> bool {
        self.wire() == 0xE
    }

    /// For wire type E, the composite kind `(T >> 4) & 7`: 1 END, 2 object, 3 vector, 4 map,
    /// 5 pointer, 6 int map, 7 string map (doc §4.5).
    pub fn composite_kind(self) -> Option<u8> {
        self.is_composite().then_some(((self.0 >> 4) & 7) as u8)
    }

    /// The field number: `T >> 7` for wire type E, else `T >> 4`.
    pub fn number(self) -> u64 {
        if self.is_composite() {
            self.0 >> 7
        } else {
            self.0 >> 4
        }
    }

    /// Whether this is the END token.
    pub fn is_end(self) -> bool {
        self.0 == END
    }
}

/// The header of an entity prefab: `kind:u8 0x00 total_len:uleb`, where `total_len` is exactly the
/// number of bytes after the header (P4 `utils/binfab_reader.py:41-50`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntityHeader {
    /// The first byte: `0x36`, `0x4E`, `0x58` or `0x3C` in 103-455 (meaning unknown).
    pub kind: u8,
    /// Offset of the first component.
    pub content_start: usize,
}

/// Detects the entity-prefab header. Files without it are header-less.
pub fn entity_header(data: &[u8]) -> Option<EntityHeader> {
    if data.len() < 4 || data[1] != 0 {
        return None;
    }
    let (len, n) = varint::read_uleb(&data[2..]).ok()?;
    let content_start = 2 + n;
    (content_start as u64)
        .checked_add(len)?
        .eq(&(data.len() as u64))
        .then_some(EntityHeader {
            kind: data[0],
            content_start,
        })
}

/// One component of an entity prefab.
#[derive(Clone, Copy)]
pub struct Component<'a> {
    file: &'a [u8],
    /// Offset of the component's type token in the file.
    pub offset: usize,
    /// Component type (315 distinct in 103-455; `0x62` holds the identity fields).
    pub kind: u64,
    /// Offset of the body in the file.
    pub body_start: usize,
    /// Body length.
    pub body_len: usize,
}

impl fmt::Debug for Component<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Component")
            .field("offset", &self.offset)
            .field("kind", &format_args!("{:#x}", self.kind))
            .field("body_start", &self.body_start)
            .field("body_len", &self.body_len)
            .finish()
    }
}

impl<'a> Component<'a> {
    /// The body bytes.
    pub fn body(&self) -> &'a [u8] {
        self.file.get(self.body_range()).unwrap_or_default()
    }

    /// Parses the body as a sequence of sections; failure offsets count from the start of the file.
    pub fn parse(&self) -> Document<'a> {
        parse_sections_in(self.file, self.body_range())
    }

    fn body_range(&self) -> std::ops::Range<usize> {
        self.body_start..self.body_start.saturating_add(self.body_len)
    }
}

/// Frames the components of an entity prefab. Returns the components read and, if the framing
/// broke, where (never seen in 103-455).
pub fn components(data: &[u8], header: EntityHeader) -> (Vec<Component<'_>>, Option<Failure>) {
    let mut out = Vec::new();
    let mut pos = header.content_start;
    while pos < data.len() {
        let at = pos;
        let rest = &data[pos..];
        let (kind, n) = match varint::read_uleb(rest) {
            Ok(v) => v,
            Err(err) => return (out, Some(Failure::from_varint(at, err))),
        };
        let len_at = pos + n;
        let (body_len, m) = match varint::read_uleb(&data[len_at..]) {
            Ok(v) => v,
            Err(err) => return (out, Some(Failure::from_varint(len_at, err))),
        };
        let body_start = len_at + m;
        let Some(body_len) = usize::try_from(body_len)
            .ok()
            .filter(|&len| len <= data.len() - body_start)
        else {
            return (
                out,
                Some(Failure {
                    offset: len_at,
                    kind: FailureKind::LengthPastEnd(body_len),
                }),
            );
        };
        out.push(Component {
            file: data,
            offset: at,
            kind,
            body_start,
            body_len,
        });
        pos = body_start + body_len;
    }
    (out, None)
}

/// A binfab file read with the doc §4.5 grammar.
#[derive(Debug, Clone)]
pub enum Binfab<'a> {
    /// A header-less file: a sequence of END-terminated objects.
    Sections(Document<'a>),
    /// An entity prefab: its header and components (bodies are parsed on demand with
    /// [`Component::parse`]).
    Entity {
        /// The header.
        header: EntityHeader,
        /// The components framed.
        components: Vec<Component<'a>>,
        /// Where the framing broke, if it did.
        framing_failure: Option<Failure>,
    },
}

/// Reads a binfab file: frames the components of an entity prefab, or parses a header-less file.
pub fn parse(data: &[u8]) -> Binfab<'_> {
    match entity_header(data) {
        Some(header) => {
            let (components, framing_failure) = components(data, header);
            Binfab::Entity {
                header,
                components,
                framing_failure,
            }
        }
        None => Binfab::Sections(parse_sections(data)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_layout() {
        let t = Token(0x38);
        assert_eq!((t.wire(), t.number(), t.composite_kind()), (8, 3, None));
        let vector = Token(0xBE); // BE 01 = 0xBE
        assert_eq!(
            (vector.wire(), vector.number(), vector.composite_kind()),
            (0xE, 1, Some(3))
        );
        let map = Token(974); // CE 07
        assert_eq!((map.number(), map.composite_kind()), (7, Some(4)));
        assert!(Token(END).is_end());
        assert_eq!(Token(END).composite_kind(), Some(1));
    }

    #[test]
    fn entity_header_and_components() {
        // kind 0x36, total length 8: component 0 (body "08 00 1E"), component 0x62 (body "1E").
        let file = [
            0x36, 0x00, 0x08, 0x00, 0x03, 0x08, 0x00, 0x1E, 0x62, 0x01, 0x1E,
        ];
        assert_eq!(entity_header(&file[..10]), None);
        let header = entity_header(&file).expect("header");
        assert_eq!(
            header,
            EntityHeader {
                kind: 0x36,
                content_start: 3
            }
        );
        let (comps, failure) = components(&file, header);
        assert_eq!(failure, None);
        assert_eq!(
            comps
                .iter()
                .map(|c| (c.offset, c.kind, c.body()))
                .collect::<Vec<_>>(),
            [(3, 0, &[0x08, 0x00, 0x1E][..]), (8, 0x62, &[0x1E][..])]
        );
        let first = comps[0].parse();
        assert_eq!(first.failure, None);
        assert_eq!(first.sections[0].str(0), Some(""));
        match parse(&file) {
            Binfab::Entity { components, .. } => assert_eq!(components.len(), 2),
            Binfab::Sections(_) => panic!("expected an entity prefab"),
        }
        // Header-less: data[1] != 0, or a length that does not match.
        assert_eq!(entity_header(&[0x08, 0x17, 0x24, 0x44]), None);
        assert_eq!(entity_header(&[0x08, 0x00, 0x18, 0x00, 0x1E]), None);
        // Broken framing: a body length past the end (crafted, since the header must match).
        let broken = [0x36, 0x00, 0x03, 0x00, 0x05, 0x1E];
        let (comps, failure) = components(&broken, entity_header(&broken).expect("header"));
        assert!(comps.is_empty());
        assert_eq!(
            failure,
            Some(Failure {
                offset: 4,
                kind: FailureKind::LengthPastEnd(5)
            })
        );
    }
}
