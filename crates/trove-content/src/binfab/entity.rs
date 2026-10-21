//! The entity framing (this project's analysis; docs/research/p4-content-formats.md §4.5 and
//! docs/research/s1-gameplay-messages.md §12.2):
//!
//! ```text
//! entity    = kind:u8  id:uleb (zigzag)  length:uleb  component*    // length == the bytes after it
//! component = type:uleb  body_length:uleb  body[body_length]
//! ```
//!
//! The same framing carries an entity prefab (id 0, so its header reads `kind 00 length`, see
//! [`super::entity_header`]), the own entity in `WORLD_LOCAL_PLAYER_LOADED` field 2 (kind `0x00`),
//! the other players and mobs of the world messages, and the items and abilities embedded in kind-5
//! pointers ([`super::Pointer`]) (OBSERVED in S1 and in 103-455). Bodies are kept as bytes; parse
//! them with [`super::parse_sections`].
//!
//! [`parse_entity`] refuses varints longer than their shortest form (none occurs in 103-455's
//! binfabs or in the own entity of the s1b capture, OBSERVED), so for every `x` it accepts,
//! `assemble_entity(&parse_entity(x)?) == x`.

use bytes::Bytes;

use super::tree::{Failure, FailureKind};
use crate::varint;

/// An entity: its kind byte, its id and its components in order.
///
/// `B` is the body type: `&[u8]` from [`parse_entity`], [`Bytes`] once owned, or anything else
/// that derefs to bytes (a `Vec<u8>` built by a writer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entity<B = Bytes> {
    /// The first byte. Entity prefabs have `0x36`, `0x4E`, `0x58` or `0x3C` (doc §4.4), the own
    /// entity `0x00` (meaning unknown).
    pub kind: u8,
    /// The entity id, zigzag-decoded; 0 in content prefabs.
    pub id: i64,
    /// Component type and body, in order.
    pub components: Vec<(u64, B)>,
}

impl<B: AsRef<[u8]>> Entity<B> {
    /// The body of the first component of this type.
    pub fn component(&self, kind: u64) -> Option<&[u8]> {
        self.components
            .iter()
            .find(|(k, _)| *k == kind)
            .map(|(_, body)| body.as_ref())
    }

    /// The number of bytes [`assemble_entity`] writes.
    pub fn encoded_len(&self) -> usize {
        let content = self.content_len();
        1 + varint::uleb_len(varint::zigzag(self.id)) + varint::uleb_len(content as u64) + content
    }

    /// The bytes after the header: the framed components.
    fn content_len(&self) -> usize {
        self.components
            .iter()
            .map(|(kind, body)| {
                let len = body.as_ref().len();
                varint::uleb_len(*kind) + varint::uleb_len(len as u64) + len
            })
            .sum()
    }
}

impl Entity<&[u8]> {
    /// The same entity with its bodies copied into [`Bytes`].
    pub fn into_owned(self) -> Entity {
        Entity {
            kind: self.kind,
            id: self.id,
            components: self
                .components
                .into_iter()
                .map(|(kind, body)| (kind, Bytes::copy_from_slice(body)))
                .collect(),
        }
    }
}

/// Reads the framing of an entity that fills all of `data`. Failure offsets count from the start of
/// `data`.
pub fn parse_entity(data: &[u8]) -> Result<Entity<&[u8]>, Failure> {
    let Some(&kind) = data.first() else {
        return Err(Failure {
            offset: 0,
            kind: FailureKind::Truncated,
        });
    };
    let mut pos = 1;
    let id = varint::unzigzag(uleb(data, &mut pos)?);
    let len_at = pos;
    let len = uleb(data, &mut pos)?;
    if len != (data.len() - pos) as u64 {
        return Err(Failure {
            offset: len_at,
            kind: FailureKind::EntityLength(len),
        });
    }
    let mut components = Vec::new();
    while pos < data.len() {
        let kind = uleb(data, &mut pos)?;
        let len_at = pos;
        let len = uleb(data, &mut pos)?;
        let Some(body) = usize::try_from(len)
            .ok()
            .and_then(|n| data.get(pos..pos.checked_add(n)?))
        else {
            return Err(Failure {
                offset: len_at,
                kind: FailureKind::LengthPastEnd(len),
            });
        };
        pos += body.len();
        components.push((kind, body));
    }
    Ok(Entity {
        kind,
        id,
        components,
    })
}

/// Writes an entity in the framing [`parse_entity`] reads, every varint in its shortest form.
pub fn assemble_entity<B: AsRef<[u8]>>(entity: &Entity<B>) -> Vec<u8> {
    let mut out = Vec::with_capacity(entity.encoded_len());
    write_entity(entity, &mut out);
    out
}

/// Appends the framed entity to `out`.
pub(crate) fn write_entity<B: AsRef<[u8]>>(entity: &Entity<B>, out: &mut Vec<u8>) {
    out.push(entity.kind);
    varint::write_uleb(varint::zigzag(entity.id), out);
    varint::write_uleb(entity.content_len() as u64, out);
    for (kind, body) in &entity.components {
        let body = body.as_ref();
        varint::write_uleb(*kind, out);
        varint::write_uleb(body.len() as u64, out);
        out.extend_from_slice(body);
    }
}

/// A uleb at `*pos` in its shortest form.
fn uleb(data: &[u8], pos: &mut usize) -> Result<u64, Failure> {
    let at = *pos;
    let (value, len) = varint::read_uleb(data.get(at..).unwrap_or_default())
        .map_err(|err| Failure::from_varint(at, err))?;
    if len != varint::uleb_len(value) {
        return Err(Failure {
            offset: at,
            kind: FailureKind::NonMinimalVarint,
        });
    }
    *pos += len;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up entity: kind 0x4E, id -3 (zigzag 5), an empty body, a body of 200 bytes (a
    /// two-byte length), a component type of two bytes, and a header length of two bytes.
    fn sample() -> Vec<u8> {
        let mut content = vec![0x00, 0x01, 0x1E, 0x2E, 0x00, 0x62, 0xC8, 0x01];
        content.extend([b'x'; 200]);
        content.extend([0xBC, 0x03, 0x01, 0x1E]);
        let mut data = vec![0x4E, 0x05];
        varint::write_uleb(content.len() as u64, &mut data);
        data.extend(content);
        data
    }

    #[test]
    fn round_trip() {
        let data = sample();
        let entity = parse_entity(&data).expect("entity");
        assert_eq!((entity.kind, entity.id), (0x4E, -3));
        assert_eq!(
            entity
                .components
                .iter()
                .map(|(k, b)| (*k, b.len()))
                .collect::<Vec<_>>(),
            [(0, 1), (0x2E, 0), (0x62, 200), (0x1BC, 1)]
        );
        assert_eq!(entity.component(0x1BC), Some(&[0x1E][..]));
        assert_eq!(entity.component(0x99), None);
        assert_eq!(entity.encoded_len(), data.len());
        assert_eq!(assemble_entity(&entity), data);
        let owned = entity.clone().into_owned();
        assert_eq!(assemble_entity(&owned), data);
        // A prefab header: kind, id 0, length; and an entity with no components.
        let prefab = [0x36, 0x00, 0x03, 0x00, 0x01, 0x1E];
        assert_eq!(
            assemble_entity(&parse_entity(&prefab).expect("prefab")),
            prefab
        );
        let empty = [0x00, 0xA2, 0x1F, 0x00];
        let entity = parse_entity(&empty).expect("empty");
        assert_eq!((entity.id, entity.components.len()), (2001, 0));
        assert_eq!(assemble_entity(&entity), empty);
    }

    #[test]
    fn bad_framing_is_refused() {
        let fail = |data: &[u8]| parse_entity(data).expect_err("refused");
        assert_eq!(fail(&[]).kind, FailureKind::Truncated);
        assert_eq!(fail(&[0x36]).kind, FailureKind::Truncated);
        assert_eq!(fail(&[0x36, 0x00]).kind, FailureKind::Truncated);
        // The header length must be the rest exactly.
        assert_eq!(
            fail(&[0x36, 0x00, 0x02, 0x00]),
            Failure {
                offset: 2,
                kind: FailureKind::EntityLength(2)
            }
        );
        assert_eq!(
            fail(&[0x36, 0x00, 0x00, 0x00]).kind,
            FailureKind::EntityLength(0)
        );
        // A body past the end; a component cut inside its length.
        assert_eq!(
            fail(&[0x36, 0x00, 0x03, 0x00, 0x05, 0x1E]),
            Failure {
                offset: 4,
                kind: FailureKind::LengthPastEnd(5)
            }
        );
        assert_eq!(
            fail(&[0x36, 0x00, 0x02, 0x62, 0x80]).kind,
            FailureKind::Truncated
        );
        // Varints that are not in their shortest form would not assemble to the same bytes.
        assert_eq!(
            fail(&[0x36, 0x80, 0x00, 0x00]),
            Failure {
                offset: 1,
                kind: FailureKind::NonMinimalVarint
            }
        );
        assert_eq!(
            fail(&[0x36, 0x00, 0x04, 0x00, 0x81, 0x00, 0x1E]).kind,
            FailureKind::NonMinimalVarint
        );
    }

    #[test]
    fn arbitrary_bytes_never_panic() {
        let mut state = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..5000 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let len = (state % 24) as usize;
            let mut data: Vec<u8> = (0..len)
                .map(|i| (state >> (i % 8 * 8)) as u8 & 0x8F)
                .collect();
            if data.len() > 2 {
                data[2] = (data.len() - 3) as u8;
            }
            if let Ok(entity) = parse_entity(&data) {
                assert_eq!(assemble_entity(&entity), data);
            }
        }
    }
}
