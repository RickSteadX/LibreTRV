//! A delve world's entry (plan D0a; entry.md §2-5, gap-1-12 §2), every value from
//! data/delves/world.yaml:
//!
//! - its `WORLD_DATA`: the world definition of [`DelveDefinition`], f28 the run's matchmaking
//!   record ([`matchmaking`]) written whole and byte for byte as the official one;
//! - `WORLD_004DBA16` in its blob form ([`DelveDefinition::blob`]): the definition again, its
//!   clock, zone level and respawn point changed, f28 the same bytes (gap-1-3 §5); the join form
//!   is the hub's ([`crate::protocol::world_clock`]);
//! - `NM_WORLD_INFO`'s f5 and f7 ([`world_info_fields`]);
//! - its three scenario services: respawn_controller's 0x3B8 ([`respawn_body`]), delve_service's
//!   0x3AC entry state ([`service_body`], [`service_entity`]) and crystal_gear_generator
//!   ([`crystal_entity`], its rows D6a's);
//! - the own 0x2F0 the frame after `WORLD_LOCAL_PLAYER_LOADED` ([`throttle_touch`]).

use libretrv_codec::{Message, RawMessage};
use libretrv_content::binfab::{self, Element, Field, Object, Value};
use libretrv_content::varint::zigzag;
use libretrv_entity::{Body, Delta, EntityBuilder, Obj, ObjectBuilder, Val};
use libretrv_world::DelveKind;
use libretrv_world::delves::{DelveOrder, MemberRow, WorldData};

use crate::protocol::{WORLD_DEFINITION_CLASS, WorldTime, wire, with_world_time};

/// Why a body here is never refused: its fields are the schema's, of their types.
const IN_SCHEMA: &str = "the delve entry's fields are in the component schema, of their types";

/// The world definition's field of the matchmaking record (FACT, gap-1-12 §2.1).
const MATCHMAKING_FIELD: u64 = 28;

/// A service entity's kind byte (OBSERVED, as every named service's; kind 27 on the wire).
const SERVICE_KIND: u8 = 0x36;

/// The scenario services' paths, their 0x0 f0 before the service's own name (OBSERVED).
const SERVICES_PATH: &str = "/kiwi/bin/server_data/scenario/services/";

/// The service entity's 0x0 f2 (OBSERVED, every service's 2).
const SERVICE_F2: i64 = 2;

/// The world-creation throttle and rolling list's component, the own 0x2F0 (FACT, index 376).
const THROTTLE_COMPONENT: u64 = 0x2F0;

/// The crystal gear generator's component (OBSERVED; its rows are D6a's).
const CRYSTAL_COMPONENT: u64 = 0x40A;

/// A delve's world definition, `WORLD_DATA` f1 (entry.md §3): its id on the wire, its seed, its
/// first zone level and its matchmaking record's bytes.
#[derive(Debug, Clone, PartialEq)]
pub struct DelveDefinition {
    /// f0, the world's id on the wire.
    pub id: i64,
    /// f4.
    pub seed: u32,
    /// f14 at the join: the first tier's zone level.
    pub level: i32,
    /// f28, written whole ([`matchmaking`]).
    pub record: Vec<u8>,
}

impl DelveDefinition {
    /// The definition's bytes with `clock` as its f9 (none at the join: the entry stamps it as
    /// it goes out), `level` as f14 and `spawn` as f15, every other value from `data`.
    #[must_use]
    pub fn encode(
        &self,
        data: &WorldData,
        clock: Option<WorldTime>,
        level: i32,
        spawn: [i32; 3],
    ) -> Vec<u8> {
        let definition = &data.definition;
        let mut world = ObjectBuilder::new(WORLD_DEFINITION_CLASS).expect(IN_SCHEMA);
        let ints = |values: &[i32]| Val::Ints(values.iter().copied().map(i64::from).collect());
        let timepoint = Obj::new().with(0, Val::I64(definition.f27_f0));
        let fields = [
            (0, Val::I64(self.id)),
            (1, Val::Int(definition.f1)),
            (4, Val::Int(i64::from(self.seed.cast_signed()))),
            (7, Val::Str(data.world.display.clone())),
            (8, scenario(data)),
            (10, Val::Str(data.world.enter_key.clone())),
            (13, Val::Bool(definition.f13)),
            (14, Val::Int(i64::from(level))),
            (15, ints(&spawn)),
            (16, Val::F32(data.world.yaw)),
            (19, Val::Int(definition.f19)),
            (24, Val::Ints(definition.f24.to_vec())),
            (25, Val::Int(definition.f25)),
            (27, Val::Obj(timepoint)),
        ];
        for (num, value) in fields {
            world.set(num, value).expect(IN_SCHEMA);
        }
        let encoded = world.encode();
        let mut doc = binfab::parse_sections(&encoded);
        let record = binfab::parse_sections(&self.record);
        if let (Some(section), Some(record)) = (doc.sections.first_mut(), record.sections.first()) {
            section.fields.push(Field {
                number: MATCHMAKING_FIELD,
                value: Value::Object(record.clone()),
            });
        }
        let bytes = binfab::encode_document(&doc);
        match clock {
            Some(time) => with_world_time(&bytes, time).unwrap_or(bytes),
            None => bytes,
        }
    }

    /// `WORLD_DATA {0: id, 1: the definition}` of the join, f14 the first level, f15 the respawn
    /// point.
    #[must_use]
    pub fn world_data(&self, data: &WorldData) -> wire::WorldData {
        wire::WorldData {
            world_id: Some(self.id),
            world: self
                .encode(data, None, self.level, data.world.respawn)
                .into(),
            ..Default::default()
        }
    }

    /// `WORLD_004DBA16 {0: id, 2: the definition}`, the blob form (gap-1-3 §5): f9 `clock`, f14
    /// `zone_level`, f15 `spawn`, f28 the join's bytes. D3b sends it at path end, D4 at a tier's
    /// start.
    #[must_use]
    pub fn blob(
        &self,
        data: &WorldData,
        clock: WorldTime,
        zone_level: i32,
        spawn: [i32; 3],
    ) -> RawMessage {
        let bytes = self.encode(data, Some(clock), zone_level, spawn);
        wire::World004dba16 {
            unknown_0: Some(self.id),
            unknown_2: Some(bytes.into()),
            ..Default::default()
        }
        .to_raw()
    }
}

/// The scenario, definition f8 (entry.md §3.2).
fn scenario(data: &WorldData) -> Val {
    let row = &data.scenario;
    let strings = |list: &[String]| Val::List(list.iter().cloned().map(Val::Str).collect());
    let services = (row.services.iter())
        .map(|(name, path)| {
            let mut service = ObjectBuilder::new("ScenarioService").expect(IN_SCHEMA);
            service
                .set(0, Val::Str(name.clone()))
                .and_then(|service| service.set(1, Val::Str(path.clone())))
                .expect(IN_SCHEMA);
            service.into_val()
        })
        .collect();
    let mut scenario = ObjectBuilder::new("Scenario").expect(IN_SCHEMA);
    let fields = [
        (0, Val::Str(row.name.clone())),
        (1, strings(&row.loot_tables)),
        (2, Val::List(vec![zone(data)])),
        (3, Val::Bool(row.ring_random)),
        (5, Val::Floats(row.hex.to_vec())),
        (6, Val::List(services)),
        (7, Val::Floats(row.f7.to_vec())),
        (9, Val::Int(row.f9)),
        (10, Val::Int(data.world.wire)),
        (12, Val::F32(row.jitter)),
        (19, Val::Str(data.world.display.clone())),
        (21, Val::Int(row.f21)),
        (23, Val::Bool(row.f23)),
        (24, strings(&row.tiers)),
        (29, Val::Bool(row.f29)),
    ];
    for (num, value) in fields {
        scenario.set(num, value).expect(IN_SCHEMA);
    }
    scenario.into_val()
}

/// The scenario's one zone (entry.md §3.2).
fn zone(data: &WorldData) -> Val {
    let row = &data.scenario.zone;
    let strings = |list: &[String]| Val::List(list.iter().cloned().map(Val::Str).collect());
    let mut zone = ObjectBuilder::new("ScenarioObjective").expect(IN_SCHEMA);
    let fields = [
        (0, Val::Str(data.world.display.clone())),
        (1, Val::Str(row.biome.clone())),
        (4, Val::Int(row.placement)),
        (6, Val::Str(row.lighting.clone())),
        (9, strings(&row.layers)),
        (11, Val::Color(row.colour)),
        (13, Val::Int(row.sprite)),
        (14, Val::Bool(row.on_map)),
        (17, strings(&row.tags)),
        (18, Val::Str(row.clouds.clone())),
        (19, Val::Int(row.count)),
        (22, Val::Int(row.f22)),
        (24, Val::Str(row.key.clone())),
    ];
    for (num, value) in fields {
        zone.set(num, value).expect(IN_SCHEMA);
    }
    zone.into_val()
}

/// WORLD_DATA f28 (`class_140934340`) of `order`, byte for byte as the official server wrote it
/// (gap-1-12 §2): all eleven fields, defaults too; f3 a bigmap in the op-byte form, cleared, then
/// each member's row as op 1 under its account, the row's five values with field 0 twice; `hub`
/// the origin hub's id on the wire, -1 for none.
#[must_use]
pub fn matchmaking(data: &WorldData, order: &DelveOrder, hub: Option<i64>) -> Vec<u8> {
    let creation = &data.creation;
    let int = |n: u64, v: i64| field(n, Value::Varint(zigzag(v)));
    let int64 = |n: u64, v: i64| field(n, Value::Fixed64(v.cast_unsigned()));
    let forced = (order.forced.iter())
        .map(|entry| {
            Value::Object(Object {
                fields: vec![
                    field(0, Value::Bytes(entry.name.as_bytes())),
                    int(1, entry.location),
                    int(2, entry.frequency),
                ],
            })
        })
        .collect();
    let members = (order.ratings.iter())
        .map(|row| (zigzag(row.account.0), Value::Object(member(row))))
        .collect();
    let record = Object {
        fields: vec![
            field(0, Value::Fixed32(order.score.to_bits())),
            field(
                1,
                Value::Vector {
                    items: forced,
                    element: Element::Composite(2),
                    header_extra: 0,
                },
            ),
            int(2, creation.types.of(order.mode)),
            field(
                3,
                Value::IntMap {
                    entries: members,
                    element: Element::Composite(2),
                    header_extra: [0, 0],
                },
            ),
            field(4, Value::Fixed32(order.share.to_bits())),
            int64(5, order.creator.map_or(-1, |creator| creator.0)),
            int64(6, creation.f6),
            int64(7, i64::from(order.cap)),
            int64(
                8,
                order.gateway.map_or(-1, |gateway| gateway.0.cast_signed()),
            ),
            int64(9, hub.unwrap_or(-1)),
            int(10, creation.f10),
        ],
    };
    binfab::encode_sections(&[record])
}

/// A member's row of f28 f3 (`class_140933dc0`): f0 the class, f1 a plain varint, f2, f3, f0
/// again the power rank (gap-1-12 §2.3).
fn member(row: &MemberRow) -> Object<'static> {
    let int = |n: u64, v: i64| field(n, Value::Varint(zigzag(v)));
    // f1 travels on wire 2 unzigzagged: the reader's signed form of the plain varint `plain`.
    let plain = (row.plain >> 1).cast_signed() ^ -((row.plain & 1).cast_signed());
    Object {
        fields: vec![
            int(0, row.class),
            field(1, Value::Signed(plain)),
            int(2, row.f2),
            int(3, row.f3),
            int(0, row.power_rank),
        ],
    }
}

/// A binfab field.
fn field(number: u64, value: Value<'_>) -> Field<'_> {
    Field { number, value }
}

/// `NM_WORLD_INFO` f5 and f7 of a delve (OBSERVED 3 and 8; f6 left out).
#[must_use]
pub fn world_info_fields(data: &WorldData) -> (i32, u32) {
    (data.world.info.f5, data.world.info.f7)
}

/// respawn_controller's rule 0x3B8 (entry.md §4.1): s0 {f0 the rule, f3 the respawn point}, s1
/// {f0 the per-player countdowns, empty, f1 the countdown, f2 the release time, none}.
#[must_use]
pub fn respawn_body(data: &WorldData) -> Vec<u8> {
    let respawn = &data.services.respawn;
    let point = data
        .world
        .respawn
        .map(|v| Value::Fixed32((v as f32).to_bits()));
    let s0 = Object {
        fields: vec![
            field(0, Value::Varint(zigzag(respawn.rule))),
            field(
                3,
                Value::FixedArray {
                    items: point.to_vec(),
                    element: Element::Scalar(0x4),
                },
            ),
        ],
    };
    let s1 = Object {
        fields: vec![
            field(
                0,
                Value::IntMap {
                    entries: Vec::new(),
                    element: Element::Composite(2),
                    header_extra: [0, 0],
                },
            ),
            field(1, Value::Fixed64(respawn.countdown_s.to_bits())),
            field(2, Value::Fixed64(respawn.release.to_bits())),
        ],
    };
    binfab::encode_sections(&[s0, s1])
}

/// The respawn service's kind, the end of its path (OBSERVED `respawn_delve`).
#[must_use]
pub fn respawn_kind(data: &WorldData) -> &str {
    service_path(data, "respawn_controller").unwrap_or("respawn_delve")
}

/// The path end the scenario gives the service `name` (world.yaml `scenario.services`).
fn service_path<'d>(data: &'d WorldData, name: &str) -> Option<&'d str> {
    (data.scenario.services.iter())
        .find(|(service, _)| service == name)
        .map(|(_, path)| path.as_str())
}

/// delve_service's 0x3AC at the world's start (gap-2-11 §0, §1.2; entry.md §5): f13 W0 + 3600,
/// f14 W0 + 450, f4 W0 + 615 (until DPD goes out, D3b), f7 the depth, f8 and f12 the mode, the
/// first record {f0 `started_ms`, f4 0, f7 cleared, f8 0.5, f10 0.5}, and the fixed fields. The
/// spawn plan, the objective, the tier keys, the decos, the rooms' list and the record's lair
/// cell and music are D2's and D3a's.
#[must_use]
pub fn service_body(data: &WorldData, order: &DelveOrder, w0: f64, started_ms: i64) -> Vec<u8> {
    let (timers, defaults) = (&data.timers, &data.service_defaults);
    let record = &defaults.record;
    let first = Obj::new()
        .with(0, Val::I64(started_ms))
        .with(4, Val::Int(record.f4))
        .with(7, Val::StrMap(Vec::new()))
        .with(8, Val::F32(record.f8))
        .with(10, Val::F32(record.f10));
    let rooms = Obj::new()
        .with(0, Val::List(Vec::new()))
        .with(1, Val::Int(defaults.rooms_f1));
    let (f0, f1, f2, f3, f4) = defaults.f19.clone();
    let f19 = Obj::new()
        .with(0, Val::Int(f0))
        .with(1, Val::Bool(f1))
        .with(2, Val::Bool(f2))
        .with(3, Val::Str(f3))
        .with(4, Val::Str(f4));
    let mode = data.creation.types.of(order.mode);
    let mut body = Body::new(data.services.delve_service.component).expect(IN_SCHEMA);
    let fields = [
        (0, Val::List(Vec::new())),
        (1, Val::List(vec![Val::Obj(first)])),
        (2, Val::Int(0)),
        (4, Val::F64(w0 + timers.f4_placeholder_s)),
        (7, Val::Int(i64::from(order.depth))),
        (8, Val::Bool(mode == data.creation.types.private)),
        (9, Val::List(Vec::new())),
        (10, Val::Int(0)),
        (11, Val::Int(defaults.f11)),
        (12, Val::Int(mode)),
        (13, Val::F64(w0 + timers.shutdown_s)),
        (14, Val::F64(w0 + timers.path_s)),
        (15, Val::Bool(defaults.f15)),
        (16, Val::Bool(defaults.f16)),
        (17, Val::Obj(rooms)),
        (18, Val::Bool(defaults.f18)),
        (19, Val::Obj(f19)),
        (20, Val::Int(0)),
        (21, Val::F32(defaults.f21)),
        (22, Val::F32(defaults.f22)),
    ];
    for (num, value) in fields {
        body.set(num, value).expect(IN_SCHEMA);
    }
    body.encode()
}

/// A scenario service's entity under `id`: its 0x0 {f0 the services' path and `name`, f2 2}
/// and its component `wire` of `body`.
fn scenario_service(id: u64, name: &str, wire: u64, body: Vec<u8>) -> Vec<u8> {
    let path = format!("{SERVICES_PATH}{name}");
    let own = Object {
        fields: vec![
            field(0, Value::Bytes(path.as_bytes())),
            field(2, Value::Varint(zigzag(SERVICE_F2))),
        ],
    };
    let mut entity = EntityBuilder::new(SERVICE_KIND, id.cast_signed());
    entity.push_raw(0, binfab::encode_sections(&[own]));
    entity.push_raw(wire, body);
    entity.assemble()
}

/// delve_service's entity under `id`, its 0x3AC `body` ([`service_body`]).
#[must_use]
pub fn service_entity(data: &WorldData, id: u64, body: Vec<u8>) -> Vec<u8> {
    let name = service_path(data, "delve_service").unwrap_or("delve_test");
    scenario_service(id, name, data.services.delve_service.component, body)
}

/// crystal_gear_generator's entity under `id`: its path and an empty 0x40A (D6a writes the
/// delve's rows, entry.md §4.2).
#[must_use]
pub fn crystal_entity(data: &WorldData, id: u64) -> Vec<u8> {
    let name = service_path(data, "crystal_gear_generator")
        .unwrap_or("delve_crystal_gear_loot_table_generator");
    let empty = binfab::encode_sections(&[Object::default()]);
    scenario_service(id, name, CRYSTAL_COMPONENT, empty)
}

/// The own 0x2F0 the frame after `WORLD_LOCAL_PLAYER_LOADED` of a delve (gap-1-9 §3.2, entry.md
/// §7.2): f0 the rolling list of the delve worlds entered, `worlds` on the wire, the newest
/// last; f1 the world-creation throttle {f2 `at`, a FILETIME, f3 the data's level}.
#[must_use]
pub fn throttle_touch(data: &WorldData, own: u64, worlds: &[i64], at: i64) -> RawMessage {
    let mut delta = Delta::new(THROTTLE_COMPONENT).expect(IN_SCHEMA);
    let level = data.throttle_touch.level;
    let bucket = Obj::new().with(2, Val::I64(at)).with(3, Val::F32(level));
    delta
        .set(0, Val::List(worlds.iter().copied().map(Val::I64).collect()))
        .and_then(|delta| delta.set(1, Val::Obj(bucket)))
        .expect(IN_SCHEMA);
    let mut run = libretrv_entity::UpdateBuilder::new();
    run.push_delta(&delta);
    crate::protocol::entity_update(own, &[run.bytes()])
}

/// How long before the entry's frame the throttle's f2 stands (OBSERVED: 0.22-0.24 s private,
/// 1.28 s public), in ms.
#[must_use]
pub fn touch_before_ms(data: &WorldData, mode: DelveKind) -> i64 {
    let touch = &data.throttle_touch;
    let seconds = match mode {
        DelveKind::Private | DelveKind::Challenge => touch.private_before_s,
        DelveKind::Public => touch.public_before_s,
    };
    (seconds * 1000.0).round() as i64
}

#[cfg(test)]
mod tests {
    use libretrv_entity::ObjectView;
    use libretrv_store::AccountId;
    use libretrv_world::delves::DelveData;

    use super::*;

    /// Run 1's record (gap-1-12 §2.2) with a made-up account and hub: f0 1150, its forced tag, f2
    /// 1, the member's row `00 01 | 12 00 | 20 c804 | 30 b804 | 00 ee05 | 1e` after the clear and
    /// op 1, f4 0.5, f5 the creator, f6 -1, f7 77, f8 the gateway, f9 the hub, f10 0.
    #[test]
    fn the_matchmaking_record_is_run_1s_byte_for_byte() {
        let data = &DelveData::builtin().world;
        let account = AccountId(5);
        let mut order = DelveOrder::private(data, 23, vec![account]);
        order.gateway = Some(libretrv_world::EntityId(226_696));
        order.forced = vec![libretrv_world::delves::ForcedEntry {
            name: "delve_matchmaker_t2".to_owned(),
            location: 13,
            frequency: 2,
        }];
        order.ratings[0] = MemberRow {
            f2: 292,
            f3: 284,
            power_rank: 375,
            ..order.ratings[0]
        };
        let bytes = matchmaking(data, &order, Some(-56_492));
        let mut expected = vec![0x04];
        expected.extend(1150.0_f32.to_le_bytes());
        let tag = b"delve_matchmaker_t2";
        expected.extend([0xbe, 0x01, 0xae, 0x01, 0x00, 0x04, 0x08, tag.len() as u8]);
        expected.extend(tag);
        expected.extend([0x10, 0x1a, 0x20, 0x04, 0x1e, 0x08]);
        expected.extend([0x20, 0x02]);
        expected.extend([0xee, 0x03, 0xae, 0x01, 0x00, 0x00, 0x01, 0x0a]);
        expected.extend([0x00, 0x01, 0x12, 0x00, 0x20, 0xc8, 0x04, 0x30, 0xb8, 0x04]);
        expected.extend([0x00, 0xee, 0x05, 0x1e, 0x04, 0x00]);
        expected.extend([0x44, 0x00, 0x00, 0x00, 0x3f]);
        for (key, value) in [(0x56, 5), (0x66, -1), (0x76, 77)] {
            expected.push(key);
            expected.extend(i64::to_le_bytes(value));
        }
        expected.extend([0x86, 0x01]);
        expected.extend(226_696_i64.to_le_bytes());
        expected.extend([0x96, 0x01]);
        expected.extend((-56_492_i64).to_le_bytes());
        expected.extend([0xa0, 0x01, 0x00, 0x1e]);
        assert_eq!(bytes, expected);
        // A public row's f1 is plain on the wire: 302 is `ae02` (gap-1-12 §2.3).
        let public = MemberRow {
            class: 4,
            plain: 302,
            ..order.ratings[0]
        };
        let row = binfab::encode_sections(&[member(&public)]);
        assert_eq!(&row[..5], [0x00, 0x08, 0x12, 0xae, 0x02]);
    }

    /// The definition holds the delve's values (entry.md §3) and f28 as given, and the blob form
    /// changes f9, f14 and f15 alone, f28 byte-identical (gap-1-3 §5); the respawn rule is the
    /// official one.
    #[test]
    fn the_definition_its_blob_and_the_respawn_rule_are_the_officials() {
        let data = &DelveData::builtin().world;
        let order = DelveOrder::private(data, 23, vec![AccountId(5)]);
        let definition = DelveDefinition {
            id: -56_881,
            seed: 3_531_775_060,
            level: 1,
            record: matchmaking(data, &order, None),
        };
        let joined = definition.world_data(data);
        let view = ObjectView::parse(WORLD_DEFINITION_CLASS, &joined.world).unwrap();
        assert_eq!(view.get(0, 10), Some(Val::Str("geode_delve".into())));
        assert_eq!(view.get(0, 14), Some(Val::Int(1)));
        assert_eq!(view.get(0, 15), Some(Val::Ints(vec![31, 217, 31])));
        assert_eq!(
            view.get(0, 16)
                .map(|yaw| matches!(yaw, Val::F32(y) if y.to_bits() == 0x3fc9_0fdb)),
            Some(true)
        );
        let Some(Val::Obj(scenario)) = view.get(0, 8) else {
            panic!("no scenario");
        };
        assert_eq!(scenario.get(0, 10), Some(&Val::Int(17)));
        let record = |bytes: &[u8]| {
            let doc = binfab::parse_sections(bytes);
            let value = doc.sections[0].get(MATCHMAKING_FIELD).unwrap().clone();
            let Value::Object(object) = value else {
                panic!("f28 is no object");
            };
            binfab::encode_sections(&[object])
        };
        assert_eq!(record(&joined.world), definition.record);
        let blob = definition.blob(data, WorldTime { age: 120.0 }, 2, [863, 224, 32]);
        let blob = wire::World004dba16::from_raw(&blob).unwrap();
        assert_eq!(blob.unknown_0, Some(-56_881));
        let blob = blob
            .unknown_2
            .as_ref()
            .map(|bytes| bytes.expose().clone())
            .unwrap();
        assert_eq!(record(&blob), definition.record);
        let view = ObjectView::parse(WORLD_DEFINITION_CLASS, &blob).unwrap();
        assert_eq!(view.get(0, 14), Some(Val::Int(2)));
        assert_eq!(view.get(0, 15), Some(Val::Ints(vec![863, 224, 32])));
        assert!(view.get(0, 9).is_some(), "the blob carries its clock");
        // The respawn rule: the official 108-byte entity's 0x3B8 (entry.md §4.1).
        let mut expected = vec![0x00, 0x04, 0x3c, 0x34];
        for v in [31.0_f32, 217.0, 31.0] {
            expected.extend(v.to_le_bytes());
        }
        expected.extend([0x1e, 0x6e, 0x2e, 0x00, 0x00, 0x04, 0x00, 0x16]);
        expected.extend(5.0_f64.to_le_bytes());
        expected.push(0x26);
        expected.extend((-1.0_f64).to_le_bytes());
        expected.push(0x1e);
        assert_eq!(respawn_body(data), expected);
    }
}
