//! Delve spawn forms, full and asset, and the parts every group's file writes into them (D0b;
//! gap-1-2 §2, §11; gap-2-10 §4).
//!
//! - The asset form ([`SpawnForm::Asset`]), for an entity with a prefab made while a player sees
//!   it: `WORLD_SPAWN_ENTITY` f2 the prefab, f1 a bare component list over the prefab, 0x2E first,
//!   then the record's parts ([`crate::protocol::asset_spawn`]).
//! - The full form ([`SpawnForm::Full`]), for the rest: f1 the whole entity, the prefab's
//!   components in its order with the record's 0x00 ([`CommonPart::Entity`]), 0x2E and other parts
//!   read in (`super::full::whole`; FACT the client builds a full-form entity from these bytes
//!   alone), without the awake fields 0x00 s0 f1 and 0x52 s0 f2 (`super::full::woken`). A prefab
//!   trvd holds no file of goes in the asset form; an entity without a prefab is its kind byte and
//!   id, 0x00, 0x2E and its parts in order. The column view's awake form ([`SpawnForm::Awake`])
//!   keeps them, its 0x00's f1 FLT_MAX (D9, [`super::view::awake_entity`]).
//!
//! A [`Part`] is written by its group's file ([`component`]): D0b's common parts here, the others
//! in `path`, `lair`, `station`, `mods`, `loot` and `records`.

use libretrv_codec::Message;
use libretrv_codec::RawMessage;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_entity::{Delta, EntityBuilder, UpdateBuilder, Val, wires};
use libretrv_world::EntityId;
use libretrv_world::delves::devices::DeviceKind;
use libretrv_world::delves::events::{CommonPart, Part};
use libretrv_world::delves::types::{SpawnForm, SpawnRecord};

const IN_SCHEMA: &str = "the delta's fields are in the component schema, of their types";

/// 0x00's f2 on a prefab entity (OBSERVED 2, gap-1-2 §5).
const ENTITY_F2: i64 = 2;

/// The component `part` writes, its wire and body; `None` for a part that is a net event alone.
#[must_use]
pub fn component(part: &Part) -> Option<(u64, Vec<u8>)> {
    match part {
        Part::Common(part) => Some(common(part)),
        Part::Path(part) => super::path::component(part),
        Part::Lair(part) => super::lair::component(part),
        Part::Station(part) => super::station::component(part),
        Part::Mods(part) => super::mods::component(part),
        Part::Loot(part) => super::loot::component(part),
        Part::Records(part) => super::records::component(part),
    }
}

/// The net event `part` on `entity`, its group's; `None` for a part that is a component alone.
#[must_use]
pub fn net(entity: EntityId, part: &Part) -> Option<RawMessage> {
    match part {
        Part::Common(_) => None,
        Part::Path(part) => super::path::net(entity, part),
        Part::Lair(part) => super::lair::net(entity, part),
        Part::Station(part) => super::station::net(entity, part),
        Part::Mods(part) => super::mods::net(entity, part),
        Part::Loot(part) => super::loot::net(entity, part),
        Part::Records(part) => super::records::net(entity, part),
    }
}

/// The component of a common part.
#[must_use]
pub fn common(part: &CommonPart) -> (u64, Vec<u8>) {
    let mut delta;
    match part {
        CommonPart::Entity { path } => {
            delta = Delta::new(wires::ENTITY).expect(IN_SCHEMA);
            delta
                .set_in(0, 0, Val::Str(path.clone()))
                .and_then(|d| d.set_in(0, 2, Val::Int(ENTITY_F2)))
                .expect(IN_SCHEMA);
        }
        CommonPart::Transform { at, yaw } => {
            delta = Delta::new(wires::TRANSFORM).expect(IN_SCHEMA);
            delta.set(0, Val::Floats(at.to_vec())).expect(IN_SCHEMA);
            if let Some(yaw) = yaw {
                let turn = crate::protocol::yaw_quaternion(yaw.to_radians());
                delta.set(6, Val::Floats(turn.to_vec())).expect(IN_SCHEMA);
            }
        }
        CommonPart::Health(health) => {
            delta = Delta::new(wires::HEALTH).expect(IN_SCHEMA);
            delta.set(22, Val::F64(*health)).expect(IN_SCHEMA);
        }
        CommonPart::Dead => {
            delta = Delta::new(wires::HEALTH).expect(IN_SCHEMA);
            delta.set(24, Val::I64(1)).expect(IN_SCHEMA);
        }
        CommonPart::Tags(tags) => {
            delta = Delta::new(wires::TAGS).expect(IN_SCHEMA);
            let tags = tags.iter().map(|tag| Val::Str(tag.clone())).collect();
            delta.set(1, Val::List(tags)).expect(IN_SCHEMA);
        }
        CommonPart::Team {
            owner,
            team,
            spawner,
            quest,
        } => {
            delta = Delta::new(wires::TEAM).expect(IN_SCHEMA);
            // The ids' eight bytes as they are.
            let id = |id: &Option<EntityId>| id.map(|id| id.0.cast_signed());
            let fields = [(0, id(owner)), (1, *team), (2, id(spawner)), (3, id(quest))];
            for (num, value) in fields {
                if let Some(value) = value {
                    delta.set(num, Val::I64(value)).expect(IN_SCHEMA);
                }
            }
        }
    }
    (delta.wire(), delta.encode())
}

/// `WORLD_SPAWN_ENTITY` of `entity` as `record` says (module docs), `shooter` its f6 and f7.
#[must_use]
pub fn spawn(
    entity: EntityId,
    record: &SpawnRecord,
    shooter: Option<(EntityId, i64)>,
) -> RawMessage {
    let transform = common(&CommonPart::Transform {
        at: record.at,
        yaw: record.yaw,
    });
    let awake = matches!(record.form, SpawnForm::Awake { .. });
    let parts: Vec<(u64, Vec<u8>)> = (record.parts.iter())
        .filter_map(|part| match part {
            Part::Common(CommonPart::Entity { path }) if awake => {
                Some(super::view::awake_entity(path))
            }
            part => component(part),
        })
        .collect();
    // A record whose parts write their own 0x2E (a deltalith's, its scale) takes no other.
    let transform = (!parts.iter().any(|(wire, _)| *wire == wires::TRANSFORM)).then_some(transform);
    let (SpawnForm::Full { kind } | SpawnForm::Awake { kind }) = record.form else {
        return asset(entity, record, transform, parts, shooter);
    };
    let mut full = parts.clone();
    let own = full.first().is_some_and(|(wire, _)| *wire == wires::ENTITY);
    if let Some(transform) = transform.clone() {
        full.insert(usize::from(own), transform);
    }
    // The whole prefab with the parts read in (D3b); 0x33C on a kind-44 entity and on trigger #1.
    // A prefab whose file trvd lacks, or whose merge fails, goes in the asset form, over which the
    // client builds the prefab: the parts alone would leave out its model and its interaction
    // (0x50, 0x68). Only an entity without a prefab is its parts alone.
    let threat = kind == 44 || record.kind == Some(DeviceKind::Trigger1);
    let whole = if record.prefab.is_empty() {
        let mut whole = EntityBuilder::new(kind << 1, entity.0.cast_signed());
        for (wire, body) in full {
            whole.push_raw(wire, body);
        }
        whole.assemble()
    } else {
        let raw = &super::full::raw;
        let prefab = raw(&record.prefab);
        let merged =
            prefab.and_then(|prefab| super::full::whole(prefab, entity.0, &full, threat, raw));
        let merged = match merged {
            Some(whole) if !awake => super::full::woken(&whole),
            merged => merged,
        };
        let Some(whole) = merged else {
            return asset(entity, record, transform, parts, shooter);
        };
        whole
    };
    super::full::spawn(entity.0, whole, record.at)
}

/// The asset form of `record`: `transform` (when its parts write none), its own 0x2E, then its
/// other parts, over its prefab; a 0x00 part is the full form's alone (the asset form names the
/// prefab in f2).
fn asset(
    entity: EntityId,
    record: &SpawnRecord,
    transform: Option<(u64, Vec<u8>)>,
    parts: Vec<(u64, Vec<u8>)>,
    shooter: Option<(EntityId, i64)>,
) -> RawMessage {
    let mut list = UpdateBuilder::new();
    let parts = parts.into_iter().filter(|(wire, _)| *wire != wires::ENTITY);
    let (own, rest): (Vec<_>, Vec<_>) = parts.partition(|(wire, _)| *wire == wires::TRANSFORM);
    for (wire, body) in transform.into_iter().chain(own).chain(rest) {
        list.push_raw(wire, body);
    }
    let list = list.bytes();
    let shooter = shooter.map(|(owner, key)| (owner.0, key));
    crate::protocol::asset_spawn(entity.0, &record.prefab, list, record.at, shooter)
}

/// `WORLD_ENTITY_UPDATE` of `entity`'s `parts`' components, in order; `None` when none writes one.
#[must_use]
pub fn update(entity: EntityId, parts: &[Part]) -> Option<RawMessage> {
    let mut run = UpdateBuilder::new();
    for (wire, body) in parts.iter().filter_map(component) {
        run.push_raw(wire, body);
    }
    (run.wires().next().is_some()).then(|| crate::protocol::entity_update(entity.0, &[run.bytes()]))
}

/// `WORLD_LOC_NOTIFICATION {0: true, 1: key, 3: f0, 4: args}` (`DelveEvent::Loc`; OBSERVED f0
/// true in the delve's lines, the checkpoint's `$DelveCheckpoint_NotSet` and the queue's).
#[must_use]
pub fn loc(key: &str, f0: i32, args: &[String]) -> RawMessage {
    wire::WorldLocNotification {
        unknown_0: Some(true),
        key: key.to_owned(),
        unknown_3: Some(f0),
        unknown_4: Some(args.to_vec()),
        ..wire::WorldLocNotification::default()
    }
    .to_raw()
}
