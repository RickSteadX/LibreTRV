//! Loot cubes, entity kind 46, and the "+n" notice of what a player collected
//! (docs/research/gear-inventory.md section 5): the spawn of a cube, one that collects itself or
//! one that waits for its owner's `Loot`, its collection, and `OnQueuedText`. Its removal is [`super::object_despawn`] and its toss
//! [`super::set_velocity`].
//!
//! The cube's own section has no class in the component schema, so it is written here with
//! trove-content's binfab writer, field by field, in the types the client reads (FACT, the loot
//! class's visitor `0x14076bdd0`, section 5.1).

use trove_codec::generated::exe_103_457 as wire;
use trove_codec::{Message, RawField, RawMessage, RawValue};
use trove_content::binfab::{Element, Field, Object, Pointer, Value, encode_sections};
use trove_content::varint::zigzag;
use trove_entity::{BuildError, EntityBuilder, UpdateBuilder, prefab_payload};
use trove_world::LootCube;

use super::entities::{cell_fields, entity_update, transform};
use super::events::net_event_message;
use super::inventory::whole_item;
use crate::world::net_event::Param;

/// The kind byte of a loot cube, entity kind 46 (OBSERVED: `5c` on every cube spawn of S1 and of
/// the capture of 2026-10-26; FACT, the kind's factory `FUN_14076b1b0`).
pub const LOOT_KIND_BYTE: u8 = 0x5c;

/// The client's "+n" notice of items gained (OBSERVED, 48 in S1, 14 in the first adventure world
/// of 2026-10-26).
pub const QUEUED_TEXT: &str = "OnQueuedText";

/// Field 4 of [`QUEUED_TEXT`], the component index the notice belongs to (OBSERVED: 84 on every
/// one; FACT: the collection `FUN_14076b410` hands the item to the collector's component of index
/// 0x54).
pub const QUEUED_TEXT_COMPONENT_ID: u32 = 84;

/// Section 1 field 1 of a cube: 1.1, as the client sets on a cube it makes (FACT, `FUN_14076aff0`;
/// OBSERVED on every official cube); its meaning is UNKNOWN.
const CUBE_F1: f32 = 1.1;

/// Section 0 field 2 of an entity: 2, as on every stranger and every official cube (OBSERVED;
/// meaning UNKNOWN, docs/research/protocol-map/player-build.md section 1).
const ENTITY_S0_F2: i64 = 2;

/// An entity's 0x00 as an item no install prefab holds carries it, section 0 alone: an empty path
/// and field 2 (OBSERVED: every official ring, S1).
pub(super) fn pathless_core() -> Vec<u8> {
    encode_sections(&[Object {
        fields: vec![field(0, Value::Bytes(b"")), field(2, int(ENTITY_S0_F2))],
    }])
}

fn int(value: i64) -> Value<'static> {
    Value::Varint(zigzag(value))
}

fn field(number: u64, value: Value<'_>) -> Field<'_> {
    Field { number, value }
}

/// `WORLD_SPAWN_ENTITY {0: cube, 1: entity, 3/4/5: cell}`: a loot cube, the form-B spawn of every
/// official cube (OBSERVED, the cubes of a mined ore in the capture of 2026-10-26; gear-inventory.md
/// sections 5.2 and 5.5). The entity is of kind 46 with its own section (0x00) and its transform
/// (0x2E) at the cube's place with its toss; the client's constructor adds the cube's other
/// components itself (FACT, `0x14076a570`: 0x7E, 0x60, 0x12, 0x2A, 0x0A, which the official spawn
/// also carried). The own section: section 0 field 0 "" and field 2 2; section 1 field 0 the
/// collector, 0 for none yet, field 1 1.1, field 2 the owner, field 4 the count, field 5 the
/// item's prefab path, field 6 the item, built by the client from that prefab under the cube's
/// item id with the item's own values over it (a rolled piece's rarity and rolls, a gem's tier:
/// the client reads its rarity off it, FACT section 5.1), field 7 whether it collects itself,
/// field 8 its flight time, 0 until collected, field 10 a drop's sound (OBSERVED), and fields 9 to
/// 13 otherwise at the client's defaults, every field the official cube carried (OBSERVED; the
/// official item rode whole, an embedded entity of the item's prefab).
///
/// # Errors
///
/// [`BuildError`] when the item's overrides do not fit their components, a bug here.
#[allow(clippy::cast_possible_wrap)]
pub fn loot_cube_spawn(
    cube: &LootCube,
    items: &trove_content::tables::ItemCatalog,
) -> Result<RawMessage, BuildError> {
    let def = items.get(&cube.prefab);
    let overrides = super::inventory::item_overrides(&cube.data, None, def)?;
    let item_pointer = prefab_payload(&cube.prefab, cube.item.0 as i64, &overrides);
    // An item no install prefab holds rides whole, its path empty (OBSERVED, the ring boxes').
    let whole = def.filter(|def| def.whole);
    let whole = whole.map(|def| whole_item(cube.item.0 as i64, &cube.data, None, def));
    let whole = whole.transpose()?;
    let (path, item) = match &whole {
        Some(whole) => (&b""[..], Pointer::Entity(embedded(whole))),
        None => (cube.prefab.as_bytes(), Pointer::Other(&item_pointer)),
    };
    let own = encode_sections(&[
        Object {
            fields: vec![field(0, Value::Bytes(b"")), field(2, int(ENTITY_S0_F2))],
        },
        Object {
            fields: vec![
                field(0, Value::Fixed64(0)),
                field(1, Value::Fixed32(CUBE_F1.to_bits())),
                field(2, Value::Fixed64(cube.owner.0)),
                field(4, int(i64::from(cube.count))),
                field(5, Value::Bytes(path)),
                field(6, Value::Pointer(item)),
                field(7, int(i64::from(cube.collects_itself))),
                field(8, Value::Fixed64(0.0f64.to_bits())),
                field(9, Value::Bytes(b"")),
                field(10, Value::Bytes(cube.sound.as_bytes())),
                field(11, int(0)),
                field(12, Value::Fixed32(1.0f32.to_bits())),
                field(13, Value::Bytes(b"")),
            ],
        },
    ]);
    let position = [cube.at.x, cube.at.y, cube.at.z];
    let mut entity = EntityBuilder::new(LOOT_KIND_BYTE, cube.cube.0 as i64);
    entity.push_raw(0x00, own);
    entity.push(&transform(position, Some(cube.toss), None));
    let mut fields = vec![
        RawField::new(0, RawValue::Varint(cube.cube.0)),
        RawField::bytes(1, entity.assemble()),
    ];
    fields.extend(cell_fields(3, position));
    Ok(RawMessage {
        type_id: wire::WorldSpawnEntity::TYPE_ID,
        fields,
    })
}

/// `entity` as the binfab writer takes it.
fn embedded(entity: &trove_entity::EmbeddedEntity) -> trove_content::binfab::Entity<&[u8]> {
    let components = entity.components.iter();
    trove_content::binfab::Entity {
        kind: entity.kind,
        id: entity.id,
        components: components
            .map(|(wire, body)| (*wire, body.as_slice()))
            .collect(),
    }
}

/// `WORLD_ENTITY_UPDATE {0: cube, 1: 0x00 delta}`: the cube flies to `collector` over `flight`
/// seconds, section 1 field 0 the collector and field 8 the flight time (OBSERVED: the update of
/// every official cube that collected itself, in the spawn's frame or 40 ms after it;
/// gear-inventory.md section 5.3). The client moves it to the collector and hides it (FACT,
/// `FUN_140280b00`).
#[must_use]
pub fn loot_cube_collected(cube: u64, collector: u64, flight: f32) -> RawMessage {
    let delta = encode_sections(&[
        Object::default(),
        Object {
            fields: vec![
                field(0, Value::Fixed64(collector)),
                field(8, Value::Fixed64(f64::from(flight).to_bits())),
            ],
        },
    ]);
    let mut run = UpdateBuilder::new();
    run.push_raw(0x00, delta);
    entity_update(cube, &[run.bytes()])
}

/// `OnQueuedText {0: own, 1: (string text), 4: 84}`: the client's "+n" notice of `items`, each
/// an item's name key, how many and whether it went to the build bag. The text is an object whose
/// field 0 is a vector of entries `{0: 1 for the build bag, else 0, 1: name key, 2: count, 3: 0.0,
/// 4: 0, 5: "", 6: 0}` (OBSERVED, every notice of the first adventure world of 2026-10-26: field 1
/// the item's name key, which the item prefab's 0x62 field 1 holds, FACT; field 2 the count,
/// summed over the item's cubes of the notice; field 0 1 for each primal block credited in four
/// goldens, docs/research/drops.md).
#[must_use]
pub fn queued_text(own: u64, items: &[(String, u32, bool)]) -> RawMessage {
    let entries = items
        .iter()
        .map(|(name_key, count, block)| {
            Value::Object(Object {
                fields: vec![
                    field(0, int(i64::from(*block))),
                    field(1, Value::Bytes(name_key.as_bytes())),
                    field(2, int(i64::from(*count))),
                    field(3, Value::Fixed32(0.0f32.to_bits())),
                    field(4, int(0)),
                    field(5, Value::Bytes(b"")),
                    field(6, int(0)),
                ],
            })
        })
        .collect();
    let text = encode_sections(&[Object {
        fields: vec![field(
            0,
            Value::Vector {
                items: entries,
                element: Element::Composite(2),
                header_extra: 0,
            },
        )],
    }]);
    net_event_message(
        own,
        QUEUED_TEXT,
        &[Param::Text(trove_codec::Secret::new(text))],
        QUEUED_TEXT_COMPONENT_ID,
    )
}

#[cfg(test)]
mod tests {
    use trove_content::binfab::{self, Value};
    use trove_entity::{EntityView, UpdateView, Val};

    use super::*;
    use crate::world::net_event::parse_params;

    fn cube(data: trove_world::ItemData, collects_itself: bool) -> LootCube {
        LootCube {
            cube: trove_world::EntityId(70_000),
            item: trove_world::EntityId(70_001),
            owner: trove_world::EntityId(41),
            prefab: "item/crafting/ore_zq".into(),
            count: 3,
            data,
            collects_itself,
            at: trove_world::Position::new(20.5, 33.5, -4.5),
            toss: [7.0, 7.0, 0.0],
            flight: 0.0,
            sound: String::new(),
        }
    }

    #[test]
    fn a_waiting_cube_does_not_collect_itself_and_carries_its_items_own_values() {
        let gear = trove_world::ItemData::Gear(trove_world::inventory::GearData {
            rarity: 5,
            level: 2,
            secondaries: 0,
            rolls: Vec::new(),
            stats: Vec::new(),
            look: None,
            ..trove_world::inventory::GearData::default()
        });
        let spawn = loot_cube_spawn(&cube(gear, false), &Default::default()).unwrap();
        let blob = spawn.field(1).unwrap().value.as_bytes().unwrap();
        let view = EntityView::parse_lenient(blob).unwrap();
        let own = view.component(0x00).unwrap();
        assert_eq!(own.get(1, 7), Some(Val::Int(0)));
        let Some(Val::Prefab { overrides, .. }) = own.get(1, 6) else {
            panic!("the item");
        };
        let wires: Vec<u64> = overrides.iter().map(|(w, _)| *w).collect();
        assert!(wires.contains(&0x62) && wires.contains(&0x100), "{wires:?}");
    }

    #[test]
    fn a_cube_spawns_whole_with_its_item_and_flies_to_its_collector() {
        // Made-up values: cube 70000, its item 70001, owner 41, three of an ore.
        let cube = cube(trove_world::ItemData::Plain, true);
        let spawn = loot_cube_spawn(&cube, &Default::default()).unwrap();
        assert_eq!(spawn.type_id, wire::WorldSpawnEntity::TYPE_ID);
        let fields: Vec<u32> = spawn.fields.iter().map(|f| f.num).collect();
        assert_eq!(fields, [0, 1, 3, 4, 5]);
        let blob = spawn.field(1).unwrap().value.as_bytes().unwrap();
        let entity = binfab::parse_entity(blob).unwrap();
        assert_eq!((entity.kind, entity.id), (LOOT_KIND_BYTE, 70_000));
        let wires: Vec<u64> = entity.components.iter().map(|(w, _)| *w).collect();
        assert_eq!(wires, [0x00, 0x2e]);
        let own = binfab::parse_sections(entity.component(0x00).unwrap());
        assert_eq!(own.failure, None);
        let s0: Vec<u64> = own.sections[0].fields.iter().map(|f| f.number).collect();
        assert_eq!(s0, [0, 2]);
        let s1 = &own.sections[1];
        let numbers: Vec<u64> = s1.fields.iter().map(|f| f.number).collect();
        assert_eq!(numbers, [0, 1, 2, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13]);
        assert_eq!(s1.get(0), Some(&Value::Fixed64(0)));
        assert_eq!(s1.get(1), Some(&Value::Fixed32(1.1f32.to_bits())));
        assert_eq!(s1.get(2), Some(&Value::Fixed64(41)));
        assert_eq!(s1.get(4), Some(&Value::Varint(6)));
        assert_eq!(
            s1.get(5).and_then(Value::as_str),
            Some("item/crafting/ore_zq")
        );
        assert_eq!(s1.get(7), Some(&Value::Varint(2)));
        // The item, built by the client from its prefab under its own id.
        let view = EntityView::parse_lenient(blob).unwrap();
        assert!(matches!(
            view.component(0x00).and_then(|c| c.get(1, 6)),
            Some(Val::Prefab { path, id: 70_001, .. }) if path == "item/crafting/ore_zq"
        ));
        let transform = view.component(0x2e).unwrap();
        assert_eq!(
            transform.field(0),
            Some(Val::Floats(vec![20.5, 33.5, -4.5]))
        );
        assert_eq!(transform.field(1), Some(Val::Floats(vec![7.0, 7.0, 0.0])));

        // The collection: the own section's collector and flight time, alone.
        let collected = loot_cube_collected(70_000, 41, 0.25);
        assert_eq!(
            collected.field(0).and_then(|f| f.value.as_int()),
            Some(70_000)
        );
        let run = collected.field(1).unwrap().value.as_bytes().unwrap();
        let update = UpdateView::parse_lenient(run).unwrap();
        let wires: Vec<u64> = update.wires().collect();
        assert_eq!(wires, [0x00]);
        let delta = binfab::parse_sections_delta(update.component(0x00).unwrap().body());
        let s1 = &delta.sections[1];
        assert_eq!(s1.get(0), Some(&Value::Fixed64(41)));
        assert_eq!(s1.get(8), Some(&Value::Fixed64(0.25f64.to_bits())));
        assert_eq!(s1.fields.len(), 2);
    }

    #[test]
    fn the_notice_names_each_item_and_its_count() {
        let notice = queued_text(
            41,
            &[
                ("$prefabs_item_zq_one_item_name".to_owned(), 1, false),
                ("$prefabs_placeable_zq_two_item_name".to_owned(), 4, true),
            ],
        );
        let event =
            <wire::WorldNetEvent as trove_codec::typed::Message>::from_raw(&notice).unwrap();
        assert_eq!(
            (event.entity_id, event.event_name.as_str()),
            (41, QUEUED_TEXT)
        );
        assert_eq!(event.event_constant, Some(QUEUED_TEXT_COMPONENT_ID));
        let params = parse_params(&event.params.bytes).unwrap();
        let [Param::Text(text)] = &params[..] else {
            panic!("one string: {params:?}");
        };
        let doc = binfab::parse_sections(text.expose());
        let Some(Value::Vector { items, .. }) = doc.sections[0].get(0) else {
            panic!("a vector");
        };
        let entries: Vec<(u64, String, u64)> = items
            .iter()
            .map(|item| {
                let Value::Object(entry) = item else {
                    panic!("an object");
                };
                let numbers: Vec<u64> = entry.fields.iter().map(|f| f.number).collect();
                assert_eq!(numbers, [0, 1, 2, 3, 4, 5, 6]);
                let (Some(Value::Varint(block)), Some(Value::Varint(count))) =
                    (entry.get(0), entry.get(2))
                else {
                    panic!("a flag and a count");
                };
                (
                    block / 2,
                    entry.get(1).and_then(Value::as_str).unwrap().to_owned(),
                    count / 2,
                )
            })
            .collect();
        assert_eq!(
            entries,
            [
                (0, "$prefabs_item_zq_one_item_name".to_owned(), 1),
                (1, "$prefabs_placeable_zq_two_item_name".to_owned(), 4)
            ]
        );
    }
}
