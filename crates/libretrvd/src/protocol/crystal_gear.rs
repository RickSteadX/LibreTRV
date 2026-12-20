//! The `crystal_gear_generator` world service of the adventure worlds from loot.yaml's
//! `gear.crystal.service_from` (`libretrv_world::drops`): a service entity whose 0x40A holds the
//! Crystal chances trvd rolls and the pieces of each level.

use libretrv_content::binfab::{Element, Field, Object, Value, encode_sections};
use libretrv_content::tables::{ItemCatalog, item_type};
use libretrv_world::data::LootCrystal;

/// The service's name, `WORLD_SERVICE_STATE` f2.
pub const CRYSTAL_GEAR_SERVICE: &str = "crystal_gear_generator";

/// The service's path, its 0x0 f0.
const CRYSTAL_GEAR_PATH: &str =
    "/kiwi/bin/server_data/scenario/services/prime_crystal_gear_loot_table_generator";

/// The service's component (index 517, which 103-457 does not register).
pub const CRYSTAL_GEAR_COMPONENT: u64 = 0x40A;

/// A service entity's kind byte (as every named service's).
const SERVICE_KIND: u8 = 0x36;

/// The top of a row's f12 range (the last range's).
const RANGE_TOP: i64 = 1_000_000;

/// The service's entity under `id`: its 0x0 and its 0x40A of `crystal`'s rows and of the pieces
/// of `items` each of their levels has.
#[must_use]
pub fn crystal_gear_entity(id: u64, crystal: &LootCrystal, items: &ItemCatalog) -> Vec<u8> {
    let own = Object {
        fields: vec![
            field(0, Value::Bytes(CRYSTAL_GEAR_PATH.as_bytes())),
            field(2, int(2)),
        ],
    };
    let mut entity = libretrv_entity::EntityBuilder::new(SERVICE_KIND, id.cast_signed());
    entity.push_raw(0, encode_sections(&[own]));
    entity.push_raw(CRYSTAL_GEAR_COMPONENT, crystal_gear_body(crystal, items));
    entity.assemble()
}

/// The 0x40A of `crystal`.
fn crystal_gear_body(crystal: &LootCrystal, items: &ItemCatalog) -> Vec<u8> {
    let rows = crystal.rows.iter().map(|row| {
        let [low, high] = row.zones.map(i64::from);
        let chance = Value::Fixed32((row.chance / 100.0).to_bits());
        let range = Value::FixedArray {
            items: vec![int(0), int(RANGE_TOP)],
            element: Element::Scalar(0),
        };
        let fields = [
            (0, Value::Bytes(b"")),
            (1, chance),
            (2, int(0)),
            (3, int(low)),
            (4, int(high)),
            (5, int(0)),
            (6, empty_vector()),
            (7, empty_map()),
            (8, int(0)),
            (9, empty_vector()),
            (10, int(0)),
            (11, Value::Fixed64(0.0_f64.to_bits())),
            (12, range),
            (13, Value::Bytes(b"")),
            (14, int(0)),
        ];
        let table = Object {
            fields: fields
                .into_iter()
                .map(|(n, value)| field(n, value))
                .collect(),
        };
        Value::Object(Object {
            fields: vec![field(0, int(row.level())), field(1, Value::Object(table))],
        })
    });
    let rows = Value::Vector {
        items: rows.collect(),
        element: Element::Composite(2),
        header_extra: 0,
    };
    let mut levels: Vec<i64> = crystal.rows.iter().map(|row| row.level()).collect();
    levels.sort_unstable();
    levels.dedup();
    let pieces: Vec<(i64, Vec<(&str, String)>)> = levels
        .into_iter()
        .map(|level| {
            let mut named: Vec<(&str, String)> = (crystal.pieces(level))
                .filter_map(|path| {
                    let def = items.get(&path)?;
                    Some((item_type::name(def.item_type)?, def.path.clone()))
                })
                .collect();
            named.sort();
            (level, named)
        })
        .collect();
    let by_level = pieces.iter().map(|(level, named)| {
        let entries = named.iter().map(|(name, path)| {
            let piece = Object {
                fields: vec![field(0, Value::Bytes(path.as_bytes()))],
            };
            (name.as_bytes(), Value::Object(piece))
        });
        let slots = Value::StringMap {
            entries: entries.collect(),
            element: Element::Composite(2),
            header_extra: [0, 0],
        };
        let key = u64::try_from(*level).unwrap_or_default();
        (
            key,
            Value::Object(Object {
                fields: vec![field(0, slots)],
            }),
        )
    });
    let by_level = Value::Map {
        entries: by_level.collect(),
        element: Element::Composite(2),
        header_extra: 0,
    };
    encode_sections(&[Object {
        fields: vec![field(0, rows), field(1, by_level)],
    }])
}

fn field(number: u64, value: Value<'_>) -> Field<'_> {
    Field { number, value }
}

/// An int, as binfab writes it: wire 0, zigzag.
fn int(value: i64) -> Value<'static> {
    Value::Varint(libretrv_content::varint::zigzag(value))
}

fn empty_vector() -> Value<'static> {
    Value::Vector {
        items: Vec::new(),
        element: Element::Composite(2),
        header_extra: 0,
    }
}

fn empty_map() -> Value<'static> {
    Value::Map {
        entries: Vec::new(),
        element: Element::Composite(2),
        header_extra: 0,
    }
}
