//! A club's world's garden on the wire (libretrv_world::club_garden): its `gardeningservice`
//! 0x39E and each player's own 0x3A0 records. Both are sent whole, at the entry in the service's
//! place and after a change as an update, whose maps written whole replace the client's (FACT,
//! the kind-6 reader: a full form after the header; libretrv_content::binfab::tree).

use libretrv_codec::RawMessage;
use libretrv_content::binfab::{Element, Field, Object, Value, encode_sections};
use libretrv_content::varint::{write_uleb, zigzag};
use libretrv_world::EntityId;
use libretrv_world::club_garden::GardenListing;
use libretrv_world::garden::Tending;

use super::entity_update;

/// The world service's component (FACT, the `gardeningservice` entity).
pub const GARDEN_SERVICE: u64 = 0x39E;

/// The player's gardening records' component (FACT, `FUN_140680c60`).
pub const GARDEN_RECORDS: u64 = 0x3A0;

/// A kind-6 map written whole of object `entries`, each keyed by the zigzag of its entity
/// (OBSERVED: club C's 270 keys, all even).
fn entity_map<'a>(entries: Vec<(EntityId, Object<'a>)>) -> Value<'a> {
    let entries = entries.into_iter();
    let entries =
        entries.map(|(entity, value)| (zigzag(entity.0.cast_signed()), Value::Object(value)));
    Value::IntMap {
        entries: entries.collect(),
        element: Element::Composite(2),
        header_extra: [0, 0],
    }
}

/// A listed plant's element: `{0: its chunk}` (INFERRED, club C's intpairs).
fn listed(entries: &[(EntityId, [i32; 2])]) -> Value<'static> {
    let element = |&(entity, [x, z]): &(EntityId, [i32; 2])| {
        let chunk = [x, z].map(|v| Value::Varint(zigzag(i64::from(v))));
        let chunk = Value::FixedArray {
            items: chunk.to_vec(),
            element: Element::Scalar(0),
        };
        (
            entity,
            Object {
                fields: vec![Field {
                    number: 0,
                    value: chunk,
                }],
            },
        )
    };
    entity_map(entries.iter().map(element).collect())
}

/// The body of `listing`'s `gardeningservice` 0x39E: f2 the cap, f4 the plants that are not
/// shared, f5 the shared, f6 0.0 (OBSERVED, every world's: `20 e807`, two empty maps, 0.0).
#[must_use]
pub fn garden_service_body(listing: &GardenListing) -> Vec<u8> {
    let cap = i64::try_from(listing.cap).unwrap_or(i64::MAX);
    let fields = vec![
        Field {
            number: 2,
            value: Value::Varint(zigzag(cap)),
        },
        Field {
            number: 4,
            value: listed(&listing.own),
        },
        Field {
            number: 5,
            value: listed(&listing.shared),
        },
        Field {
            number: 6,
            value: Value::Fixed32(0),
        },
    ];
    encode_sections(&[Object { fields }])
}

/// The body of a player's 0x3A0 holding `records`, each `{0: count, 1: tag, 2: stamp, 3: again}`
/// by its plant's upkeep entity (FACT, the record class `FUN_1407dcca0`; f4 never sent).
#[must_use]
pub fn garden_records_body<'a>(records: &'a [(EntityId, Tending)]) -> Vec<u8> {
    let record = |(entity, record): &'a (EntityId, Tending)| -> (EntityId, Object<'a>) {
        let stamp = Object {
            fields: vec![Field {
                number: 0,
                value: Value::Fixed64(record.stamp.cast_unsigned()),
            }],
        };
        let again = if record.again { zigzag(1) } else { 0 };
        let fields = vec![
            Field {
                number: 0,
                value: Value::Varint(zigzag(record.count)),
            },
            Field {
                number: 1,
                value: Value::Bytes(record.tag.as_bytes()),
            },
            Field {
                number: 2,
                value: Value::Object(stamp),
            },
            Field {
                number: 3,
                value: Value::Varint(again),
            },
        ];
        (*entity, Object { fields })
    };
    let map = entity_map(records.iter().map(record).collect());
    encode_sections(&[Object {
        fields: vec![Field {
            number: 1,
            value: map,
        }],
    }])
}

/// The update of `entity`'s component `wire` to `body` written whole.
#[must_use]
pub fn whole_update(entity: u64, wire: u64, body: &[u8]) -> RawMessage {
    let mut component = Vec::new();
    write_uleb(wire, &mut component);
    write_uleb(body.len() as u64, &mut component);
    component.extend_from_slice(body);
    entity_update(entity, &[component])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every world's service as captured, cap 500 and no plant (OBSERVED, entity 15).
    #[test]
    fn an_empty_garden_is_the_observed_service() {
        let listing = GardenListing {
            cap: 500,
            ..GardenListing::default()
        };
        let observed = "20e807ee042e00000400ee052e0000040064000000001e";
        let body: String = garden_service_body(&listing)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(body, observed);
    }
}
