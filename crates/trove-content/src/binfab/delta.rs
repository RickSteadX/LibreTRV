//! Component deltas: the bodies of `WORLD_ENTITY_UPDATE`, which change parts of a component the
//! client already holds (docs/research/s7-net-events.md section 3.3).
//!
//! A delta body is the grammar of [`super::parse_sections`] with three differences:
//!
//! - a vector carries its element tag `H` but no header varint `X`, and only the elements that
//!   change, each behind its index token `(i << 4) | 4`, in rising order, then `08`;
//! - a kind-6 or kind-7 map may carry no header varints, adds entries as `01 <key> <value>` and
//!   removes them as `03 <key>`, then `04 00`;
//! - a field left out is unchanged.
//!
//! A vector or map written whole (with its header varints) reads as in a full body: after the
//! element tag, a token that is an index token, a map entry token or a terminator means a delta,
//! anything else is the header varint of a whole one (INFERRED: the header varints seen are small
//! numbers that are never such tokens).
//!
//! [`delta_pointers`] walks a delta and returns where its kind-5 pointers are, so that the
//! entities they embed (the abilities of an ability bar) can be found and renumbered by structure;
//! [`replace_pointers`] writes a delta with some pointers' payloads replaced. Nothing else of the
//! delta is interpreted, and every other byte is written back as read.

use std::ops::Range;

use super::tree::{Element, Failure, FailureKind, MAX_DEPTH};
use super::{COMPOSITE_TERMINATOR, END, KEYED_ENTRY, KEYED_TERMINATOR, Token};
use crate::varint;

/// The token that removes an entry of a kind-6 or kind-7 map in a delta.
pub const KEYED_REMOVE: u64 = 0x03;

/// A kind-5 pointer of a delta: its uleb length at `start`, its payload at `payload`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PointerSpan {
    /// Where the pointer's length starts.
    pub start: usize,
    /// The payload (`00` for null, `01 01` and an entity for an embedded entity).
    pub payload: Range<usize>,
}

/// What a walk of a delta found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeltaWalk {
    /// The kind-5 pointers at the top level of the delta (pointers inside the entities they embed
    /// are not walked), in order.
    pub pointers: Vec<PointerSpan>,
    /// Vectors read in delta form (no header varint).
    pub delta_vectors: usize,
    /// Vectors read whole (with the header varint).
    pub whole_vectors: usize,
    /// Map entries removed (`03 <key>`).
    pub removed_entries: usize,
    /// Elements read in delta-form vectors (the ones that change).
    pub delta_elements: usize,
    /// The elements of the delta-form vectors that are fields of a top-level section, in order:
    /// each from its index token to its end, so that one can be left out ([`remove_spans`]).
    pub elements: Vec<ElementSpan>,
}

/// An element of a delta-form vector ([`DeltaWalk::elements`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElementSpan {
    /// Its index in the vector.
    pub index: u64,
    /// Its bytes, the index token included.
    pub range: Range<usize>,
}

/// `body` without the bytes of `spans` (sorted, not overlapping): a delta without some of its
/// elements ([`DeltaWalk::elements`]) still walks, since the elements left keep their rising
/// index tokens.
#[must_use]
pub fn remove_spans(body: &[u8], spans: &[Range<usize>]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len());
    let mut at = 0;
    for span in spans {
        if span.start >= at && span.end <= body.len() {
            out.extend_from_slice(&body[at..span.start]);
            at = span.end;
        }
    }
    out.extend_from_slice(&body[at..]);
    out
}

/// Walks `body` as a delta of END-terminated sections to its end.
///
/// # Errors
///
/// The [`Failure`] where the grammar stopped.
pub fn delta_pointers(body: &[u8]) -> Result<DeltaWalk, Failure> {
    let mut walker = Walker {
        data: body,
        pos: 0,
        depth: 0,
        walk: DeltaWalk::default(),
    };
    while walker.pos < body.len() {
        walker.object()?;
    }
    Ok(walker.walk)
}

/// A kind-5 payload as updates write it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeltaPointer<'a> {
    /// `00`: no entity.
    Null,
    /// `01 01` and an entity in the framing of [`super::parse_entity`], as full bodies write it.
    Entity(super::Entity<&'a [u8]>),
    /// `00`, a uleb-length prefab path, the entity's zigzag id, then what the entity changes
    /// against its prefab (`rest`), as updates and mob spawns write it (OBSERVED,
    /// docs/research/s7-spawn-and-chat.md section 3.2).
    Prefab {
        /// The prefab path, relative to `prefabs/` without extension.
        path: &'a [u8],
        /// The entity id.
        id: i64,
        /// Where the id's varint is in the payload.
        id_at: Range<usize>,
        /// The bytes after the id.
        rest: &'a [u8],
    },
    /// Any other payload.
    Other(&'a [u8]),
}

/// Reads a kind-5 payload of a delta (see [`DeltaPointer`]).
#[must_use]
pub fn read_delta_pointer(payload: &[u8]) -> DeltaPointer<'_> {
    match super::Pointer::read(payload) {
        super::Pointer::Null => return DeltaPointer::Null,
        super::Pointer::Entity(entity) => return DeltaPointer::Entity(entity),
        super::Pointer::Other(_) => {}
    }
    let prefab = || -> Option<DeltaPointer<'_>> {
        let rest = payload.strip_prefix(&[0x00])?;
        let (len, at) = varint::read_uleb(rest).ok()?;
        let len = usize::try_from(len).ok().filter(|len| *len > 0)?;
        let path = rest.get(at..at + len)?;
        let id_start = 1 + at + len;
        let (zz, id_len) = varint::read_uleb(payload.get(id_start..)?).ok()?;
        if id_len != varint::uleb_len(zz) {
            return None;
        }
        Some(DeltaPointer::Prefab {
            path,
            id: varint::unzigzag(zz),
            id_at: id_start..id_start + id_len,
            rest: &payload[id_start + id_len..],
        })
    };
    prefab().unwrap_or(DeltaPointer::Other(payload))
}

/// `body` with the payload of each pointer of `walk` that `replace` gives a new payload for
/// replaced (with its length written anew), everything else as it is.
#[must_use]
pub fn replace_pointers(
    body: &[u8],
    walk: &DeltaWalk,
    mut replace: impl FnMut(&[u8]) -> Option<Vec<u8>>,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len());
    let mut at = 0;
    for pointer in &walk.pointers {
        let payload = &body[pointer.payload.clone()];
        if let Some(new) = replace(payload) {
            out.extend_from_slice(&body[at..pointer.start]);
            varint::write_uleb(new.len() as u64, &mut out);
            out.extend_from_slice(&new);
            at = pointer.payload.end;
        }
    }
    out.extend_from_slice(&body[at..]);
    out
}

struct Walker<'a> {
    data: &'a [u8],
    pos: usize,
    depth: usize,
    walk: DeltaWalk,
}

impl Walker<'_> {
    fn fail<T>(&self, offset: usize, kind: FailureKind) -> Result<T, Failure> {
        Err(Failure { offset, kind })
    }

    fn uleb(&mut self) -> Result<u64, Failure> {
        let at = self.pos;
        match varint::read_uleb(&self.data[at..]) {
            Ok((value, len)) if len == varint::uleb_len(value) => {
                self.pos += len;
                Ok(value)
            }
            Ok(_) => self.fail(at, FailureKind::NonMinimalVarint),
            Err(err) => Err(Failure::from_varint(at, err)),
        }
    }

    fn peek(&self) -> Option<u64> {
        varint::read_uleb(&self.data[self.pos..])
            .ok()
            .map(|(value, _)| value)
    }

    fn take(&mut self, len: usize) -> Result<Range<usize>, Failure> {
        let at = self.pos;
        if len > self.data.len() - at {
            return self.fail(at, FailureKind::Truncated);
        }
        self.pos += len;
        Ok(at..self.pos)
    }

    fn bytes(&mut self) -> Result<Range<usize>, Failure> {
        let at = self.pos;
        let len = self.uleb()?;
        match usize::try_from(len)
            .ok()
            .filter(|&n| n <= self.data.len() - self.pos)
        {
            Some(n) => self.take(n),
            None => self.fail(at, FailureKind::LengthPastEnd(len)),
        }
    }

    fn deeper(&mut self, at: usize) -> Result<(), Failure> {
        if self.depth >= MAX_DEPTH {
            return self.fail(at, FailureKind::TooDeep);
        }
        self.depth += 1;
        Ok(())
    }

    /// Fields up to and including END.
    fn object(&mut self) -> Result<(), Failure> {
        loop {
            let at = self.pos;
            if at >= self.data.len() {
                return self.fail(at, FailureKind::Truncated);
            }
            let raw = self.uleb()?;
            if raw == END {
                return Ok(());
            }
            let token = Token(raw);
            match token.composite_kind() {
                Some(kind) => self.composite(at, kind)?,
                None => self.scalar(at, token.wire())?,
            }
        }
    }

    fn scalar(&mut self, at: usize, nibble: u8) -> Result<(), Failure> {
        match nibble {
            0x0 | 0x2 => self.uleb().map(drop),
            0x4 => self.take(4).map(drop),
            0x6 => self.take(8).map(drop),
            0x8 => self.bytes().map(drop),
            0xC => {
                self.deeper(at)?;
                let tag_at = self.pos;
                let (count, element) = Element::from_tag(self.uleb()?);
                for _ in 0..count {
                    self.element(tag_at, element)?;
                }
                self.depth -= 1;
                Ok(())
            }
            0xA => {
                self.deeper(at)?;
                self.uleb()?;
                self.object()?;
                self.depth -= 1;
                Ok(())
            }
            other => self.fail(at, FailureKind::WireType(other)),
        }
    }

    fn composite(&mut self, at: usize, kind: u8) -> Result<(), Failure> {
        match kind {
            2 => {
                self.deeper(at)?;
                self.object()?;
                self.depth -= 1;
                Ok(())
            }
            3 => self.vector(at),
            4 => self.map(at),
            5 => {
                let start = self.pos;
                let payload = self.bytes()?;
                self.walk.pointers.push(PointerSpan { start, payload });
                Ok(())
            }
            6 => self.keyed(at, false),
            7 => self.keyed(at, true),
            other => self.fail(at, FailureKind::CompositeKind(other)),
        }
    }

    fn element(&mut self, tag_at: usize, element: Element) -> Result<(), Failure> {
        match element {
            Element::Scalar(nibble) => self.scalar(tag_at, nibble),
            Element::Composite(kind) => self.composite(tag_at, kind),
        }
    }

    /// An element; an object element goes on with further sections while the next token is
    /// none of `stops`.
    fn element_sections(
        &mut self,
        tag_at: usize,
        element: Element,
        stop: impl Fn(u64) -> bool,
    ) -> Result<(), Failure> {
        self.element(tag_at, element)?;
        if element != Element::Composite(2) {
            return Ok(());
        }
        while let Some(next) = self.peek() {
            if stop(next) {
                break;
            }
            self.deeper(tag_at)?;
            self.object()?;
            self.depth -= 1;
        }
        Ok(())
    }

    fn vector(&mut self, at: usize) -> Result<(), Failure> {
        self.deeper(at)?;
        let tag_at = self.pos;
        let (count, element) = Element::from_tag(self.uleb()?);
        let is_index = |token: u64| token & 0xF == 4;
        let delta = self
            .peek()
            .is_some_and(|next| is_index(next) || next == COMPOSITE_TERMINATOR);
        if delta {
            self.walk.delta_vectors += 1;
        } else {
            self.uleb()?;
            self.walk.whole_vectors += 1;
        }
        let mut last: Option<u64> = None;
        loop {
            let token_at = self.pos;
            let token = self.uleb()?;
            if token == COMPOSITE_TERMINATOR {
                break;
            }
            let index = token >> 4;
            let rising = last.is_none_or(|last| index > last);
            if !is_index(token) || !rising || index >= count {
                let expected = (last.map_or(0, |l| l + 1) << 4) | 4;
                return self.fail(
                    token_at,
                    FailureKind::IndexToken {
                        expected,
                        found: token,
                    },
                );
            }
            last = Some(index);
            if delta {
                self.walk.delta_elements += 1;
            }
            self.element_sections(tag_at, element, |next| {
                next == COMPOSITE_TERMINATOR || (is_index(next) && next >> 4 > index)
            })?;
            // A top-level section's fields are read at depth 0, so its vectors at depth 1.
            if delta && self.depth == 1 {
                self.walk.elements.push(ElementSpan {
                    index,
                    range: token_at..self.pos,
                });
            }
        }
        self.depth -= 1;
        Ok(())
    }

    fn map(&mut self, at: usize) -> Result<(), Failure> {
        self.deeper(at)?;
        let tag_at = self.pos;
        let (_, element) = Element::from_tag(self.uleb()?);
        let is_key = |token: u64| token & 0xF == 2;
        if !self
            .peek()
            .is_some_and(|next| is_key(next) || next == COMPOSITE_TERMINATOR)
        {
            self.uleb()?;
        }
        loop {
            let key_at = self.pos;
            let token = self.uleb()?;
            if token == COMPOSITE_TERMINATOR {
                break;
            }
            if !is_key(token) {
                return self.fail(key_at, FailureKind::MapKey(token));
            }
            self.element_sections(tag_at, element, |next| {
                next == COMPOSITE_TERMINATOR || is_key(next)
            })?;
        }
        self.depth -= 1;
        Ok(())
    }

    fn keyed(&mut self, at: usize, string_keys: bool) -> Result<(), Failure> {
        self.deeper(at)?;
        let tag_at = self.pos;
        let (_, element) = Element::from_tag(self.uleb()?);
        let is_entry = |token: u64| {
            token == KEYED_ENTRY || token == KEYED_REMOVE || token == KEYED_TERMINATOR[0]
        };
        if !self.peek().is_some_and(is_entry) {
            self.uleb()?;
            self.uleb()?;
        }
        loop {
            let token_at = self.pos;
            let token = self.uleb()?;
            if token == KEYED_TERMINATOR[0] {
                let end_at = self.pos;
                let second = self.uleb()?;
                if second != KEYED_TERMINATOR[1] {
                    return self.fail(end_at, FailureKind::Terminator(second));
                }
                break;
            }
            if token != KEYED_ENTRY && token != KEYED_REMOVE {
                return self.fail(token_at, FailureKind::EntryToken(token));
            }
            if string_keys {
                self.bytes()?;
            } else {
                self.uleb()?;
            }
            if token == KEYED_REMOVE {
                self.walk.removed_entries += 1;
                continue;
            }
            self.element_sections(tag_at, element, is_entry)?;
        }
        self.depth -= 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binfab::{Entity, Pointer, assemble_entity, parse_entity};

    /// An ability entity as a pointer payload.
    fn ability(id: i64, path: &[u8]) -> Vec<u8> {
        let mut body = vec![0x08];
        varint::write_uleb(path.len() as u64, &mut body);
        body.extend_from_slice(path);
        body.push(0x1e);
        let mut payload = Pointer::ENTITY.to_vec();
        payload.extend(assemble_entity(&Entity {
            kind: 0x36,
            id,
            components: vec![(0u64, body)],
        }));
        payload
    }

    /// A delta of a slot container: field 1 a vector of 60 slot records, of which slots 2 and 7
    /// change: `{f0: pointer}` and `{f0: null, f1: 0}`.
    fn bar_delta(first: &[u8]) -> Vec<u8> {
        // be 01: field 1, vector; then H for 60 records (composite kind 2): (60 << 7) | 0x2E.
        let mut out = vec![0xbe, 0x01];
        varint::write_uleb((60 << 7) | 0x2e, &mut out);
        out.push(0x24); // index 2
        out.push(0x5e); // field 0, kind 5
        varint::write_uleb(first.len() as u64, &mut out);
        out.extend_from_slice(first);
        out.push(0x1e);
        out.push(0x74); // index 7
        out.extend([0x5e, 0x01, 0x00, 0x10, 0x00, 0x1e]);
        out.push(0x08);
        out.push(0x1e);
        out
    }

    #[test]
    fn a_delta_vector_walks_and_its_pointers_are_found() {
        let payload = ability(4321, b"abilities/zq/one");
        let body = bar_delta(&payload);
        let walk = delta_pointers(&body).unwrap();
        assert_eq!(walk.delta_vectors, 1);
        assert_eq!(walk.whole_vectors, 0);
        assert_eq!(walk.pointers.len(), 2);
        assert_eq!(&body[walk.pointers[0].payload.clone()], payload.as_slice());
        assert_eq!(&body[walk.pointers[1].payload.clone()], &[0x00]);

        // Renumber the entity: the length before it follows the new size.
        let renumbered = replace_pointers(&body, &walk, |payload| {
            let entity = parse_entity(payload.strip_prefix(&Pointer::ENTITY[..])?).ok()?;
            let mut out = Pointer::ENTITY.to_vec();
            out.extend(assemble_entity(&Entity {
                kind: entity.kind,
                id: 1 << 40,
                components: entity.components,
            }));
            Some(out)
        });
        let again = delta_pointers(&renumbered).unwrap();
        let payload = &renumbered[again.pointers[0].payload.clone()];
        let entity = parse_entity(&payload[2..]).unwrap();
        assert_eq!(entity.id, 1 << 40);
        assert_eq!(
            renumbered.len(),
            body.len() + (varint::uleb_len(varint::zigzag(1 << 40)) - 2)
        );
        // Without replacements the bytes stay.
        assert_eq!(replace_pointers(&body, &walk, |_| None), body);

        // The two slots are elements; without the first, the delta still walks.
        assert_eq!(
            walk.elements.iter().map(|e| e.index).collect::<Vec<_>>(),
            [2, 7]
        );
        assert_eq!(walk.delta_elements, 2);
        let fewer = remove_spans(&body, &[walk.elements[0].range.clone()]);
        let left = delta_pointers(&fewer).unwrap();
        assert_eq!(left.elements.len(), 1);
        assert_eq!(left.elements[0].index, 7);
        assert_eq!(left.pointers.len(), 1);
        assert_eq!(
            remove_spans(&body, &[]),
            body,
            "nothing removed, nothing changes"
        );
        // A prefab pointer as updates write it: 00, the path, the id, then the rest.
        let mut prefab = vec![0x00, 0x10];
        prefab.extend_from_slice(b"abilities/zq/two");
        varint::write_uleb(varint::zigzag(77), &mut prefab);
        prefab.extend([0x02, 0x00]);
        match read_delta_pointer(&prefab) {
            DeltaPointer::Prefab {
                path,
                id,
                id_at,
                rest,
            } => {
                assert_eq!(path, b"abilities/zq/two");
                assert_eq!(id, 77);
                assert_eq!(&prefab[id_at], &[0x9a, 0x01]);
                assert_eq!(rest, &[0x02, 0x00]);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(read_delta_pointer(&[0x00]), DeltaPointer::Null);
        assert!(matches!(
            read_delta_pointer(payload),
            DeltaPointer::Entity(_)
        ));
        assert!(matches!(
            read_delta_pointer(&[0x07, 0x01]),
            DeltaPointer::Other(_)
        ));
    }

    #[test]
    fn whole_vectors_and_keyed_map_deltas_walk() {
        // Field 0 a whole vector of two varints (H, X = 0, elements, 08); field 1 a kind-6 map
        // delta adding key 5 (a varint) and removing key 9.
        let mut body = vec![0x3e, 0x20, 0x00, 0x04, 0x02, 0x14, 0x04, 0x08];
        body.extend([0xee, 0x01]); // field 1, kind 6: (1 << 7) | (6 << 4) | 0xE
        body.push(0x10); // H: one element of wire 0
        body.extend([0x01, 0x05, 0x02, 0x03, 0x09, 0x04, 0x00, 0x1e]);
        let walk = delta_pointers(&body).unwrap();
        assert_eq!(walk.whole_vectors, 1);
        assert_eq!(walk.removed_entries, 1);
        assert!(walk.pointers.is_empty());
    }

    #[test]
    fn broken_deltas_fail_without_panicking() {
        let payload = ability(5, b"abilities/zq/one");
        let body = bar_delta(&payload);
        assert_eq!(
            delta_pointers(&[]).unwrap(),
            DeltaWalk::default(),
            "no change"
        );
        for len in 1..body.len() {
            assert!(delta_pointers(&body[..len]).is_err(), "{len}");
        }
        // Falling index tokens.
        let bad = [0x3e, 0x50, 0x14, 0x02, 0x04, 0x02, 0x08, 0x1e];
        assert!(matches!(
            delta_pointers(&bad),
            Err(Failure {
                kind: FailureKind::IndexToken { .. },
                ..
            })
        ));
        for byte in 0..=255u8 {
            let _ = delta_pointers(&[byte, byte, 0x1e]);
            let _ = delta_pointers(&[0xbe, byte, 0x24, byte, 0x08, 0x1e]);
        }
    }
}
