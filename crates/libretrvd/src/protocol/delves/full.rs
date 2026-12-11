//! The whole-prefab full form (D3b; gap-1-2 §2, §5): a full `WORLD_SPAWN_ENTITY`'s f1 is the
//! prefab's components in prefab order with the entity's own values read into them, then the
//! components added at runtime (0x76 on mobs), then 0x33C, the empty threat table, on every
//! kind-44 entity and on trigger #1 (FACT install order + OBSERVED, conn 6).
//!
//! [`whole`] reads each override (a delta body, as the asset form and updates write them) into the
//! prefab's body field by field: a vector delta's elements into the elements the prefab holds, a
//! map delta's entries into its entries. A prefab pointer of a delta (`00`, path, id, overrides,
//! the asset form's ability items) becomes the embedded entity a full body holds (`01 01`, the
//! entity), built the same way from that prefab (OBSERVED: the full form's 0x16 items are
//! embedded kind-27 entities; no full body holds a prefab pointer, `binfab::Pointer::Other`).
//!
//! trvd keeps the install's bytes of the delve prefabs ([`keep`], from the install's content,
//! `world::tables::of_install`); without them, or for a body the merge cannot read, the caller
//! sends the asset form, over which the client builds the prefab itself.
//!
//! Left: the official serializer leaves out never-sent and owner-only fields (0x4E and 0x112
//! empty, 0x02's owner fields); trvd sends them as the prefab holds them, values the client
//! would read from its own prefab in the asset form.

use std::collections::HashMap;
use std::sync::OnceLock;

use bytes::Bytes;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawField, RawMessage, RawValue};
use libretrv_content::binfab::{
    self, DeltaEntry, DeltaPointer, Entity, Object, Pointer, Value, read_delta_pointer,
};
use libretrv_content::tables::Prefabs;
use libretrv_content::varint;
use libretrv_world::delves::DelveData;
use libretrv_world::delves::events::CommonPart;

/// The threat table, a kind-44 entity's last component (OBSERVED, body `1e`: one empty section).
pub const THREAT: u64 = 0x33C;

/// An empty section, the threat table's whole body.
const EMPTY: [u8; 1] = [0x1e];

static PREFABS: OnceLock<HashMap<String, Bytes>> = OnceLock::new();

/// The prefabs whose files trvd keeps for the full form: every prefab a delve stands a device or
/// a prop as ([`DelveData::device_prefabs`]), and the content's delve creatures and decorations
/// with the abilities the creatures' slots name.
#[must_use]
pub fn delve_paths(prefabs: &Prefabs) -> Vec<String> {
    let devices = DelveData::builtin().device_prefabs();
    let mut paths: Vec<String> = devices.iter().map(|path| path.to_lowercase()).collect();
    for prefab in prefabs.iter() {
        let path = &prefab.path;
        if path.starts_with("npc/delve/") {
            paths.push(path.to_lowercase());
            let abilities = prefab.brain_abilities();
            paths.extend(abilities.iter().map(|path| path.to_lowercase()));
        } else if path.starts_with("placeable/deco/delve/") {
            paths.push(path.to_lowercase());
        }
    }
    paths.sort_unstable();
    paths.dedup();
    paths
}

/// Keeps the install's bytes of `prefabs` (paths below `prefabs/`, no extension) for the full
/// form, read through `read`; the first call's set stays. Those `read` refuses are left out.
pub fn keep<'p>(
    prefabs: impl IntoIterator<Item = &'p str>,
    read: impl Fn(&str) -> Option<Bytes>,
) -> usize {
    let kept: HashMap<String, Bytes> = (prefabs.into_iter())
        .filter_map(|path| Some((path.to_owned(), read(&format!("prefabs/{path}.binfab"))?)))
        .collect();
    let count = kept.len();
    let _ = PREFABS.set(kept);
    count
}

/// The kept bytes of the prefab `path`.
#[must_use]
pub fn raw(path: &str) -> Option<&'static [u8]> {
    let kept = PREFABS.get()?;
    let found = kept.get(path).or_else(|| kept.get(&path.to_lowercase()));
    found.map(|bytes| &bytes[..])
}

/// `WORLD_SPAWN_ENTITY {0: entity, 1: whole, 3/4/5: the cell of at}`: the full form.
#[must_use]
pub fn spawn(entity: u64, whole: Vec<u8>, at: [f32; 3]) -> RawMessage {
    let mut fields = vec![
        RawField::new(0, RawValue::Varint(entity)),
        RawField::bytes(1, whole),
    ];
    fields.extend(crate::protocol::entities::cell_fields(3, at));
    RawMessage {
        type_id: wire::WorldSpawnEntity::TYPE_ID,
        fields,
    }
}

/// A delve mob's send in the full form (gap-1-2 §5 row M1): its prefab `path`'s components with
/// 0x00 {f0 `path`, f2 2} and the asset form's `overrides` read in, 0x76 after them, 0x33C
/// last. `None` without the prefab's bytes or where a body cannot be read: the asset form then.
#[must_use]
pub fn mob(entity: u64, path: &str, overrides: &[u8], at: [f32; 3]) -> Option<RawMessage> {
    let mut parts = vec![own(path)];
    parts.extend(components(overrides)?);
    let whole = whole(raw(path)?, entity, &parts, true, &raw)?;
    Some(spawn(entity, whole, at))
}

/// The entity `id` over the prefab `prefab` (its file's bytes) with `parts` (wire, delta body)
/// read in, in the full form's framing; `threat` appends 0x33C when it is missing. `prefab_of`
/// gives the bytes of the prefabs that pointers name. `None` when a body cannot be read or a
/// pointer's prefab is unknown.
#[must_use]
pub fn whole<'p>(
    prefab: &[u8],
    id: u64,
    parts: &[(u64, Vec<u8>)],
    threat: bool,
    prefab_of: &dyn Fn(&str) -> Option<&'p [u8]>,
) -> Option<Vec<u8>> {
    let base = binfab::parse_entity(prefab).ok()?;
    let mut components: Vec<(u64, Vec<u8>)> = Vec::new();
    for (wire, body) in &base.components {
        let mut body = body.to_vec();
        for (_, delta) in parts.iter().filter(|(part, _)| part == wire) {
            body = merge(&body, delta, prefab_of)?;
        }
        components.push((*wire, body));
    }
    for (wire, delta) in parts {
        match components.iter_mut().find(|(have, _)| have == wire) {
            Some(_) if base.components.iter().any(|(have, _)| have == wire) => {}
            Some((_, body)) => *body = merge(body, delta, prefab_of)?,
            None => components.push((*wire, merge(&EMPTY, delta, prefab_of)?)),
        }
    }
    if threat && !components.iter().any(|(wire, _)| *wire == THREAT) {
        components.push((THREAT, EMPTY.to_vec()));
    }
    let id = i64::try_from(id).ok()?;
    Some(binfab::assemble_entity(&Entity {
        kind: base.kind,
        id,
        components,
    }))
}

/// The whole `entity` in the woken (create) form: without the awake form's 0x00 s0 f1 and 0x52
/// s0 f2, which a prefab holds (OBSERVED: every woken send of the checkpoint, the monoliths, the
/// deltaliths and trigger #1 leaves them out, every awake one holds them; gap-2-9 §5.1). `None`
/// where a body cannot be read.
#[must_use]
pub fn woken(entity: &[u8]) -> Option<Vec<u8>> {
    let base = binfab::parse_entity(entity).ok()?;
    let mut components = Vec::with_capacity(base.components.len());
    for (wire, body) in &base.components {
        let awake = match *wire {
            0x00 => 1,
            0x52 => 2,
            _ => {
                components.push((*wire, body.to_vec()));
                continue;
            }
        };
        let doc = binfab::parse_sections(body);
        if !doc.is_complete() {
            return None;
        }
        let mut sections = doc.sections;
        if let Some(first) = sections.first_mut() {
            first.fields.retain(|field| field.number != awake);
        }
        components.push((*wire, binfab::encode_sections(&sections)));
    }
    Some(binfab::assemble_entity(&Entity {
        kind: base.kind,
        id: base.id,
        components,
    }))
}

/// 0x00 {f0 `path`, f2 2}: an entity's own part naming its prefab.
fn own(path: &str) -> (u64, Vec<u8>) {
    super::forms::common(&CommonPart::Entity {
        path: path.to_owned(),
    })
}

/// The components of a bare component list (an asset form's overrides).
#[must_use]
pub fn components(list: &[u8]) -> Option<Vec<(u64, Vec<u8>)>> {
    let mut at = 0;
    let mut out = Vec::new();
    while at < list.len() {
        let (wire, used) = varint::read_uleb(&list[at..]).ok()?;
        at += used;
        let (len, used) = varint::read_uleb(&list[at..]).ok()?;
        at += used;
        let end = at.checked_add(usize::try_from(len).ok()?)?;
        out.push((wire, list.get(at..end)?.to_vec()));
        at = end;
    }
    Some(out)
}

/// The full body `body` with the delta body `delta` read in.
fn merge<'p>(
    body: &[u8],
    delta: &[u8],
    prefab_of: &dyn Fn(&str) -> Option<&'p [u8]>,
) -> Option<Vec<u8>> {
    let full = binfab::parse_sections(body);
    let change = binfab::parse_sections_delta(delta);
    if !full.is_complete() || !change.is_complete() {
        return None;
    }
    // The embedded entities the delta's prefab pointers become, built first.
    let mut payloads = Vec::new();
    for section in &change.sections {
        prefab_pointers(section, &mut payloads);
    }
    let mut built: Vec<(&[u8], Vec<u8>)> = Vec::new();
    for payload in payloads {
        let DeltaPointer::Prefab { path, id, rest, .. } = read_delta_pointer(payload) else {
            continue;
        };
        let path = std::str::from_utf8(path).ok()?;
        // Its 0x00 names its prefab, as the full form's items do (OBSERVED conn 6, id 59).
        let mut parts = vec![own(path)];
        parts.extend(components(rest)?);
        let entity = whole(
            prefab_of(path)?,
            id.try_into().ok()?,
            &parts,
            false,
            prefab_of,
        )?;
        built.push((payload, [&Pointer::ENTITY[..], &entity].concat()));
    }
    let embedded: HashMap<&[u8], &[u8]> = (built.iter())
        .map(|(payload, entity)| (*payload, &entity[..]))
        .collect();
    let mut sections = full.sections;
    for (i, section) in change.sections.iter().enumerate() {
        if i >= sections.len() {
            sections.push(Object::default());
        }
        merge_object(&mut sections[i], section, &embedded)?;
    }
    Some(binfab::encode_sections(&sections))
}

/// The payloads of the prefab pointers in `object`, depth first.
fn prefab_pointers<'a>(object: &Object<'a>, out: &mut Vec<&'a [u8]>) {
    for field in &object.fields {
        pointers_in(&field.value, out);
    }
}

fn pointers_in<'a>(value: &Value<'a>, out: &mut Vec<&'a [u8]>) {
    match value {
        Value::Pointer(Pointer::Other(payload)) => out.push(payload),
        Value::Object(object) | Value::Tagged { object, .. } => prefab_pointers(object, out),
        Value::Sections(objects) => objects.iter().for_each(|o| prefab_pointers(o, out)),
        Value::FixedArray { items, .. } | Value::Vector { items, .. } => {
            items.iter().for_each(|v| pointers_in(v, out));
        }
        Value::Map { entries, .. } | Value::IntMap { entries, .. } => {
            entries.iter().for_each(|(_, v)| pointers_in(v, out));
        }
        Value::StringMap { entries, .. } => entries.iter().for_each(|(_, v)| pointers_in(v, out)),
        Value::VectorDelta { entries, .. } => entries.iter().for_each(|(_, v)| pointers_in(v, out)),
        Value::MapDelta { entries, .. } | Value::IntMapDelta { entries, .. } => {
            (entries.iter().filter_map(|(_, e)| e.value())).for_each(|v| pointers_in(v, out));
        }
        Value::StringMapDelta { entries, .. } => {
            (entries.iter().filter_map(|(_, e)| e.value())).for_each(|v| pointers_in(v, out));
        }
        _ => {}
    }
}

type Embedded<'e> = HashMap<&'e [u8], &'e [u8]>;

/// `delta`'s fields read into `object`, a new field in number order.
fn merge_object<'a>(
    object: &mut Object<'a>,
    delta: &Object<'a>,
    embedded: &Embedded<'a>,
) -> Option<()> {
    for field in &delta.fields {
        let at = object
            .fields
            .iter()
            .position(|have| have.number == field.number);
        let old = at.map(|at| object.fields[at].value.clone());
        let value = merge_value(old, &field.value, embedded)?;
        match at {
            Some(at) => object.fields[at].value = value,
            None => {
                let at = (object.fields.iter())
                    .position(|have| have.number > field.number)
                    .unwrap_or(object.fields.len());
                let field = binfab::Field {
                    number: field.number,
                    value,
                };
                object.fields.insert(at, field);
            }
        }
    }
    Some(())
}

/// The value `old` holds once `delta` is read into it (`None` for a field the body lacks).
fn merge_value<'a>(
    old: Option<Value<'a>>,
    delta: &Value<'a>,
    embedded: &Embedded<'a>,
) -> Option<Value<'a>> {
    Some(match delta {
        Value::Object(change) => {
            let mut object = match old {
                Some(Value::Object(object)) => object,
                _ => Object::default(),
            };
            merge_object(&mut object, change, embedded)?;
            Value::Object(object)
        }
        Value::Sections(changes) => {
            let mut sections = match old {
                Some(Value::Sections(sections)) => sections,
                Some(Value::Object(object)) => vec![object],
                _ => Vec::new(),
            };
            for (i, change) in changes.iter().enumerate() {
                if i >= sections.len() {
                    sections.push(Object::default());
                }
                merge_object(&mut sections[i], change, embedded)?;
            }
            Value::Sections(sections)
        }
        Value::VectorDelta {
            count,
            reset,
            entries,
            element,
        } => {
            let (mut items, header_extra) = match old {
                Some(Value::Vector {
                    items,
                    header_extra,
                    ..
                }) => (items, header_extra),
                _ => (Vec::new(), 0),
            };
            let keep = reset.map_or(*count, |reset| reset.min(*count));
            items.truncate(usize::try_from(keep).ok()?);
            for (index, change) in entries {
                let index = usize::try_from(*index).ok()?;
                if index < items.len() {
                    let old = std::mem::replace(&mut items[index], Value::Varint(0));
                    items[index] = merge_value(Some(old), change, embedded)?;
                } else if index == items.len() {
                    items.push(merge_value(None, change, embedded)?);
                } else {
                    return None;
                }
            }
            // An element the delta leaves at its default cannot be written whole here.
            (items.len() as u64 == *count).then_some(())?;
            Value::Vector {
                items,
                element: *element,
                header_extra,
            }
        }
        Value::MapDelta {
            entries, element, ..
        } => {
            let (mut held, header_extra) = match old {
                Some(Value::Map {
                    entries,
                    header_extra,
                    ..
                }) => (entries, header_extra),
                _ => (Vec::new(), 0),
            };
            keyed(&mut held, entries, embedded)?;
            Value::Map {
                entries: held,
                element: *element,
                header_extra,
            }
        }
        Value::IntMapDelta {
            entries, element, ..
        } => {
            let (mut held, header_extra) = match old {
                Some(Value::IntMap {
                    entries,
                    header_extra,
                    ..
                }) => (entries, header_extra),
                _ => (Vec::new(), [0, 0]),
            };
            keyed(&mut held, entries, embedded)?;
            Value::IntMap {
                entries: held,
                element: *element,
                header_extra,
            }
        }
        Value::StringMapDelta {
            entries, element, ..
        } => {
            let (mut held, header_extra) = match old {
                Some(Value::StringMap {
                    entries,
                    header_extra,
                    ..
                }) => (entries, header_extra),
                _ => (Vec::new(), [0, 0]),
            };
            keyed(&mut held, entries, embedded)?;
            Value::StringMap {
                entries: held,
                element: *element,
                header_extra,
            }
        }
        whole => embed(whole, embedded)?,
    })
}

/// A map's `held` entries with `changes` read in: op 1 a fresh entry, op 2 into the one held (or
/// fresh), op 3 removed.
fn keyed<'a, K: PartialEq + Copy>(
    held: &mut Vec<(K, Value<'a>)>,
    changes: &[(K, DeltaEntry<'a>)],
    embedded: &Embedded<'a>,
) -> Option<()> {
    for (key, change) in changes {
        let at = held.iter().position(|(have, _)| have == key);
        let value = match (change, at) {
            (DeltaEntry::Remove, Some(at)) => {
                held.remove(at);
                continue;
            }
            (DeltaEntry::Remove, None) => continue,
            (DeltaEntry::Replace(value), _) => merge_value(None, value, embedded)?,
            (DeltaEntry::Update(value), at) => {
                let old = at.map(|at| held[at].1.clone());
                merge_value(old, value, embedded)?
            }
        };
        match at {
            Some(at) => held[at].1 = value,
            None => held.push((*key, value)),
        }
    }
    Some(())
}

/// A value written whole, its prefab pointers the embedded entities `embedded` holds.
fn embed<'a>(value: &Value<'a>, embedded: &Embedded<'a>) -> Option<Value<'a>> {
    let each = |items: &[Value<'a>]| -> Option<Vec<Value<'a>>> {
        items.iter().map(|item| embed(item, embedded)).collect()
    };
    let object = |object: &Object<'a>| -> Option<Object<'a>> {
        let fields = (object.fields.iter())
            .map(|field| {
                Some(binfab::Field {
                    number: field.number,
                    value: embed(&field.value, embedded)?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Object { fields })
    };
    Some(match value {
        // A patch of the entity held (`01 00`) is not read in here.
        Value::Pointer(Pointer::Other(payload)) => {
            Value::Pointer(Pointer::Other(embedded.get(payload)?))
        }
        Value::Object(inner) => Value::Object(object(inner)?),
        Value::Sections(inner) => Value::Sections(inner.iter().map(object).collect::<Option<_>>()?),
        Value::Vector {
            items,
            element,
            header_extra,
        } => Value::Vector {
            items: each(items)?,
            element: *element,
            header_extra: *header_extra,
        },
        Value::Map {
            entries,
            element,
            header_extra,
        } => Value::Map {
            entries: (entries.iter())
                .map(|(key, item)| Some((*key, embed(item, embedded)?)))
                .collect::<Option<_>>()?,
            element: *element,
            header_extra: *header_extra,
        },
        other => other.clone(),
    })
}

#[cfg(test)]
mod tests {
    use libretrv_entity::{Delta, EntityBuilder, UpdateBuilder, Val, wires};

    use super::*;

    const IN_SCHEMA: &str = "test bodies are in the schema";

    /// A made-up kind-44 prefab: 0x00 {f0 "", f2 2}, 0x2E {f0 origin}, 0xD4 {f1 [a]}, 0x02 {f22
    /// 10.0}; an ability prefab of kind 27 with 0x00 alone.
    fn prefabs() -> (Vec<u8>, Vec<u8>) {
        let mut entity = Delta::new(wires::ENTITY).expect(IN_SCHEMA);
        entity.set_in(0, 2, Val::Int(2)).expect(IN_SCHEMA);
        let mut place = Delta::new(wires::TRANSFORM).expect(IN_SCHEMA);
        place.set(0, Val::Floats(vec![0.0; 3])).expect(IN_SCHEMA);
        let mut tags = Delta::new(wires::TAGS).expect(IN_SCHEMA);
        tags.set(1, Val::List(vec![Val::Str("a".to_owned())]))
            .expect(IN_SCHEMA);
        let mut health = Delta::new(wires::HEALTH).expect(IN_SCHEMA);
        health.set(22, Val::F64(10.0)).expect(IN_SCHEMA);
        let mut mob = EntityBuilder::new(88, 0);
        for delta in [&entity, &place, &tags, &health] {
            mob.push_raw(delta.wire(), whole_body(delta));
        }
        let mut ability = EntityBuilder::new(54, 0);
        ability.push_raw(wires::ENTITY, whole_body(&entity));
        (mob.assemble(), ability.assemble())
    }

    /// A delta that sets fields as a full body (no vector or map deltas in it).
    fn whole_body(delta: &Delta) -> Vec<u8> {
        let doc_bytes = delta.encode();
        let doc = binfab::parse_sections_delta(&doc_bytes);
        let sections: Vec<Object<'_>> = doc.sections.clone();
        let full = (sections.iter())
            .map(|section| {
                let mut object = Object::default();
                merge_object(&mut object, section, &HashMap::new()).unwrap();
                object
            })
            .collect::<Vec<_>>();
        binfab::encode_sections(&full)
    }

    /// The full form keeps the prefab's components in its order with the parts read in, a
    /// vector's appended element among the prefab's, a pointer to a prefab embedded whole under
    /// its id, the runtime components after them and 0x33C last; on the install (env-gated) a
    /// delve path mob and its shot read back whole.
    #[test]
    fn the_full_form_is_the_prefab_with_the_parts_read_in() {
        let (mob, ability) = prefabs();
        let prefab_of = |path: &str| (path == "abilities/shot").then_some(&ability[..]);
        let mut place = Delta::new(wires::TRANSFORM).expect(IN_SCHEMA);
        place
            .set(0, Val::Floats(vec![1.0, 2.0, 3.0]))
            .expect(IN_SCHEMA);
        let mut tags = Delta::new(wires::TAGS).expect(IN_SCHEMA);
        (tags.set_index(1, 2, 1, Val::Str("noloot".to_owned()))).expect(IN_SCHEMA);
        let slot = Val::prefab_with("abilities/shot", 59, Vec::new());
        let mut slots = Delta::new(0x16).expect(IN_SCHEMA);
        slots
            .set_index(0, 1, 0, Val::Obj(libretrv_entity::Obj::new().with(0, slot)))
            .expect(IN_SCHEMA);
        let mut list = UpdateBuilder::new();
        for delta in [&place, &tags, &slots] {
            list.push_raw(delta.wire(), delta.encode());
        }
        let parts = components(&list.bytes()).unwrap();
        let full = whole(&mob, 58, &parts, true, &prefab_of).expect("a full form");
        let entity = binfab::parse_entity(&full).unwrap();
        assert_eq!((entity.kind, entity.id), (88, 58));
        let wires: Vec<u64> = entity.components.iter().map(|(wire, _)| *wire).collect();
        assert_eq!(wires, [0x00, 0x2E, 0xD4, 0x02, 0x16, THREAT]);
        let body = |wire: u64| {
            let (_, body) = entity.components.iter().find(|(w, _)| *w == wire).unwrap();
            binfab::parse_sections(body)
        };
        let tags = body(0xD4);
        let tags: Vec<&str> = (tags.root().unwrap().items(1).unwrap().iter())
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(tags, ["a", "noloot"]);
        assert!(body(0x02).is_complete() && body(0x2E).is_complete());
        let slots = body(0x16);
        let item = &slots.root().unwrap().items(0).unwrap()[0];
        let Value::Object(item) = item else {
            panic!("{item:?}")
        };
        let Some(Value::Pointer(Pointer::Entity(shot))) = item.get(0) else {
            panic!("{item:?}")
        };
        assert_eq!((shot.kind, shot.id), (54, 59));
        let named = binfab::parse_sections(shot.components[0].1);
        assert_eq!(named.root().unwrap().str(0), Some("abilities/shot"));
        assert!(whole(&mob, 58, &parts, true, &|_| None).is_none());

        // On the install: a path mob over its own prefab and its shot's.
        let Ok(install) = std::env::var("TRV_INSTALL") else {
            return;
        };
        let install = libretrv_content::Install::open(install).unwrap();
        let read = |path: &str| install.read(&format!("prefabs/{path}.binfab")).ok();
        let (mob, shot) = (
            read("npc/delve/path/floateye_pumpkin").unwrap(),
            read("abilities/delve/path/floateye_pumpkin_shoot").unwrap(),
        );
        let prefab_of = |path: &str| {
            (path == "abilities/delve/path/floateye_pumpkin_shoot").then_some(&shot[..])
        };
        let slot = Val::prefab_with(
            "abilities/delve/path/floateye_pumpkin_shoot",
            59,
            Vec::new(),
        );
        let mut slots = Delta::new(0x16).expect(IN_SCHEMA);
        (slots.set_index(
            0,
            16,
            0,
            Val::Obj(libretrv_entity::Obj::new().with(0, slot)),
        ))
        .expect(IN_SCHEMA);
        let parts = [
            (slots.wire(), slots.encode()),
            (place.wire(), place.encode()),
        ];
        let full = whole(&mob, 58, &parts, true, &prefab_of).expect("the install's full form");
        let entity = binfab::parse_entity(&full).unwrap();
        assert_eq!(
            entity.components.last().map(|(wire, _)| *wire),
            Some(THREAT)
        );
        for (wire, body) in &entity.components {
            assert!(binfab::parse_sections(body).is_complete(), "{wire:#x}");
        }
    }
}
