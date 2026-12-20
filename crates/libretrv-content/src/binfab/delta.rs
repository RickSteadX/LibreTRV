//! Component deltas: the bodies of `WORLD_ENTITY_UPDATE`, which change parts of a component the
//! client already holds.

use std::ops::Range;

use crate::varint;

/// The token that removes an entry of a kind-6 or kind-7 map in a delta.
pub const KEYED_REMOVE: u64 = 0x03;

/// A kind-5 payload as updates write it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeltaPointer<'a> {
    /// `00`: no entity.
    Null,
    /// `01 01` and an entity in the framing of [`super::parse_entity`], as full bodies write it.
    Entity(super::Entity<&'a [u8]>),
    /// `00`, a uleb-length prefab path, the entity's zigzag id, then what the entity changes
    /// against its prefab (`rest`), as updates and mob spawns write it.
    Prefab {
        /// The prefab path, relative to `prefabs/` without extension.
        path: &'a [u8],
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binfab::{Entity, Pointer, assemble_entity};

    #[test]
    fn reads_delta_pointer_kinds() {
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
        let mut entity = Pointer::ENTITY.to_vec();
        entity.extend(assemble_entity(&Entity {
            kind: 0x36,
            id: 4321,
            components: vec![(0u64, vec![0x1e])],
        }));
        assert!(matches!(
            read_delta_pointer(&entity),
            DeltaPointer::Entity(_)
        ));
        assert!(matches!(
            read_delta_pointer(&[0x07, 0x01]),
            DeltaPointer::Other(_)
        ));
    }
}
