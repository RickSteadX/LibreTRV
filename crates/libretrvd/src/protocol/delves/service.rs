//! The delve_service 0x3AC deltas (D0b; exe.md "Delve service 0x3ac"): a [`ServiceDelta`] of the
//! world's model ([`libretrv_world::delves::service`]) as one `WORLD_ENTITY_UPDATE` of the
//! service's entity, in the official forms (OBSERVED, the delve captures):
//!
//! - an append to f0 or f1: the count, `reset@from`, the new elements from `from` (a whole vector
//!   from 0);
//! - a change in place: the elements by index, each its changed fields; a tier's new players (f6,
//!   a `bigmap`) in the op-1 form, a changed player in the op-2 form (op 2 for all when both, which
//!   makes a missing entry at the client's defaults as op 1 does);
//! - f3, f9, f17 and f19 whole; the requirement tree's nodes as polymorphic objects {f0 key, f1
//!   {section 0 empty, section 1 the node's fields, a set's children in its f0}};
//! - the single fields alone.

use libretrv_codec::RawMessage;
use libretrv_content::binfab::{self, Value};
use libretrv_content::varint::zigzag;
use libretrv_entity::{Body, BuildError, Delta, Obj, UpdateBuilder, Val};
use libretrv_world::delves::WorldData;
use libretrv_world::delves::service::{
    Fields, PlayerOp, Pulse, Requirement, Rooms, SVal, ServiceChange, ServiceDelta, ServiceState,
};

/// A field value as the schema's writer takes it.
fn val(value: &SVal) -> Val {
    match value {
        SVal::Int(v) => Val::Int(*v),
        SVal::Bool(v) => Val::Bool(*v),
        SVal::F32(v) => Val::F32(*v),
        SVal::F64(v) => Val::F64(*v),
        SVal::I64(v) => Val::I64(*v),
        SVal::Str(v) => Val::Str(v.clone()),
        SVal::Strs(v) => Val::List(v.iter().cloned().map(Val::Str).collect()),
        SVal::Coord(v) => Val::Ints(v.iter().copied().map(i64::from).collect()),
    }
}

/// An object of `fields`, in number order, and `more` after them in number order too.
fn object(fields: &Fields, more: Vec<(u64, Val)>) -> Obj {
    let mut all: Vec<(u64, Val)> = fields.iter().map(|(num, v)| (*num, val(v))).collect();
    all.extend(more);
    all.sort_by_key(|(num, _)| *num);
    all.into_iter()
        .fold(Obj::new(), |obj, (num, value)| obj.with(num, value))
}

/// A requirement node as its polymorphic object (module docs).
fn requirement(node: &Requirement) -> Val {
    let mut inner = Obj::new();
    let own = node.fields.iter().map(|(num, v)| (*num, val(v)));
    let children = (!node.children.is_empty()).then(|| {
        (
            0,
            Val::List(node.children.iter().map(requirement).collect()),
        )
    });
    let mut fields: Vec<(u64, Val)> = own.chain(children).collect();
    fields.sort_by_key(|(num, _)| *num);
    for (num, value) in fields {
        inner.put(1, num, value);
    }
    Val::Obj(
        Obj::new()
            .with(0, Val::Str(node.key.clone()))
            .with(1, Val::Obj(inner)),
    )
}

/// f17's object.
fn rooms(rooms: &Rooms) -> Val {
    let list = rooms
        .rooms
        .iter()
        .map(|room| Val::Obj(object(&room.fields(), Vec::new())));
    Val::Obj(
        Obj::new()
            .with(0, Val::List(list.collect()))
            .with(1, Val::Int(rooms.count)),
    )
}

/// f19's object.
fn pulse(pulse: &Pulse) -> Val {
    Val::Obj(
        Obj::new()
            .with(0, Val::Int(pulse.tier))
            .with(1, Val::Bool(pulse.f1))
            .with(2, Val::Bool(pulse.f2))
            .with(3, Val::Str(pulse.f3.clone()))
            .with(4, Val::Str(pulse.f4.clone())),
    )
}

/// The elements `items` of a vector of `count` from `from`: an append after a reset there, the
/// whole vector from 0.
fn appended(count: u64, from: u64, items: Vec<Val>) -> Val {
    if from == 0 {
        Val::List(items)
    } else {
        Val::Appended { count, from, items }
    }
}

/// The 0x3AC delta of `changes` (module docs), its component `data`'s delve_service.
///
/// # Errors
///
/// A value the schema refuses, which the model's types rule out.
pub fn delta(data: &WorldData, changes: &[ServiceChange]) -> Result<Delta, BuildError> {
    let mut delta = Delta::new(data.services.delve_service.component)?;
    for change in changes {
        match change {
            ServiceChange::SpawnsAppended { count, from, rows } => {
                let items = rows.iter().map(|row| Val::Obj(object(row, Vec::new())));
                delta.set(0, appended(*count, *from, items.collect()))?;
            }
            ServiceChange::SpawnsChanged { count, rows } => {
                let items = rows
                    .iter()
                    .map(|(i, row)| (*i, Val::Obj(object(row, Vec::new()))));
                delta.set(
                    0,
                    Val::Elements {
                        count: *count,
                        items: items.collect(),
                    },
                )?;
            }
            ServiceChange::TiersAppended { count, from, tiers } => {
                let items = tiers.iter().map(|(fields, players)| {
                    let players = players
                        .iter()
                        .map(|(id, data)| (id.0, Val::Obj(object(data, Vec::new()))));
                    let players: Vec<(u64, Val)> = players.collect();
                    // In a whole vector the map is whole; in an append its entries are op 1.
                    let more = match (*from, players.is_empty()) {
                        (_, true) => Vec::new(),
                        (0, false) => vec![(6, Val::Map(players))],
                        (_, false) => vec![(6, Val::Inserted(players))],
                    };
                    Val::Obj(object(fields, more))
                });
                delta.set(1, appended(*count, *from, items.collect()))?;
            }
            ServiceChange::TiersChanged { count, tiers } => {
                let items = tiers.iter().map(|(i, change)| {
                    let fresh =
                        (change.players.iter()).all(|(_, op)| matches!(op, PlayerOp::Insert(_)));
                    let players = change.players.iter().map(|(id, op)| {
                        let (PlayerOp::Insert(fields) | PlayerOp::Patch(fields)) = op;
                        (id.0, Val::Obj(object(fields, Vec::new())))
                    });
                    let players: Vec<(u64, Val)> = players.collect();
                    let more = match (players.is_empty(), fresh) {
                        (true, _) => Vec::new(),
                        (false, true) => vec![(6, Val::Inserted(players))],
                        (false, false) => vec![(6, Val::Entries(players))],
                    };
                    (*i, Val::Obj(object(&change.fields, more)))
                });
                delta.set(
                    1,
                    Val::Elements {
                        count: *count,
                        items: items.collect(),
                    },
                )?;
            }
            ServiceChange::Requirement(node) => {
                delta.set(3, requirement(node))?;
            }
            ServiceChange::Deltaliths(prefabs) => {
                let prefabs = prefabs.iter().cloned().map(Val::Str);
                delta.set(9, Val::List(prefabs.collect()))?;
            }
            ServiceChange::Rooms(all) => {
                delta.set(17, rooms(all))?;
            }
            ServiceChange::Pulse(timer) => {
                delta.set(19, pulse(timer))?;
            }
            ServiceChange::Scalars(fields) => {
                for (num, value) in fields {
                    delta.set(*num, val(value))?;
                }
            }
        }
    }
    Ok(delta)
}

/// The whole 0x3AC of `state`, as an entry holds it (D4: a late joiner's entry, from what the
/// players already in the world hold): every vector whole; a tier's players (f6) a whole bigmap
/// in the official form (`whole_bigmaps`), its accomplishments (f7) empty and its f8 and f10
/// given; the single fields all but the empty strings. The entry's state gives the entry's own
/// body (`entry::service_body`).
///
/// # Errors
///
/// A value the schema refuses, which the model's types rule out.
pub fn body(data: &WorldData, state: &ServiceState) -> Result<Vec<u8>, BuildError> {
    let mut body = Body::new(data.services.delve_service.component)?;
    let spawns = (state.spawns.iter()).map(|row| Val::Obj(object(&row.fields(), Vec::new())));
    body.set(0, Val::List(spawns.collect()))?;
    let tiers = state.tiers.iter().map(|record| {
        let players: Vec<(u64, Val)> = (record.players.iter())
            .map(|pd| {
                let fields = object(&pd.fields(), Vec::new());
                (pd.player.cast_unsigned(), Val::Obj(fields))
            })
            .collect();
        let mut more = vec![
            (7, Val::StrMap(Vec::new())),
            (8, Val::F32(record.f8)),
            (10, Val::F32(record.f10)),
        ];
        if !players.is_empty() {
            more.push((6, Val::Map(players)));
        }
        let fields: Fields = (record.fields().into_iter())
            .filter(|(num, _)| *num != 8 && *num != 10)
            .collect();
        Val::Obj(object(&fields, more))
    });
    body.set(1, Val::List(tiers.collect()))?;
    if let Some(node) = &state.requirement {
        body.set(3, requirement(node))?;
    }
    let decos = state.deltaliths.iter().cloned().map(Val::Str);
    body.set(9, Val::List(decos.collect()))?;
    body.set(17, rooms(&state.rooms))?;
    body.set(19, pulse(&state.pulse))?;
    for (num, value) in state.scalars.all_fields() {
        if !matches!(&value, SVal::Str(text) if text.is_empty()) {
            body.set(num, val(&value))?;
        }
    }
    Ok(whole_bigmaps(body.encode()))
}

/// `bytes`, a whole 0x3AC, with each tier record's players (f1's elements' f6), which the entity
/// crate writes in the map form, in the official whole form of a bigmap: H, X X2, then `01`, the
/// zigzag key and the element for each, then `04 00` (OBSERVED, the hub's portalservice 0xAC).
fn whole_bigmaps(bytes: Vec<u8>) -> Vec<u8> {
    let mut doc = binfab::parse_sections(&bytes);
    if doc.failure.is_some() {
        return bytes;
    }
    for section in &mut doc.sections {
        for field in section.fields.iter_mut().filter(|field| field.number == 1) {
            let Value::Vector { items, .. } = &mut field.value else {
                continue;
            };
            for item in items {
                let Value::Object(record) = item else {
                    continue;
                };
                for players in record.fields.iter_mut().filter(|field| field.number == 6) {
                    if let Value::Map {
                        entries, element, ..
                    } = &mut players.value
                    {
                        let entries = std::mem::take(entries).into_iter();
                        players.value = Value::IntMap {
                            entries: entries
                                .map(|(key, v)| (zigzag(key.cast_signed()), v))
                                .collect(),
                            element: *element,
                            header_extra: [0, 0],
                        };
                    }
                }
            }
        }
    }
    binfab::encode_sections(&doc.sections)
}

/// `WORLD_ENTITY_UPDATE {0: the service's entity, 1: its 0x3AC delta}` of `delta`.
///
/// # Errors
///
/// As [`delta`].
pub fn update(data: &WorldData, service: &ServiceDelta) -> Result<RawMessage, BuildError> {
    let mut run = UpdateBuilder::new();
    run.push_delta(&delta(data, &service.changes)?);
    Ok(crate::protocol::entity_update(
        service.entity.0,
        &[run.bytes()],
    ))
}

#[cfg(test)]
mod tests {
    use libretrv_content::binfab;
    use libretrv_content::varint::{write_uleb, zigzag};
    use libretrv_entity::{Change, ComponentView, Note};
    use libretrv_world::delves::DelveData;
    use libretrv_world::delves::service::{DelveService, Room, ServiceState, SpawnRow, TierRecord};
    use libretrv_world::{EntityId, EntityIds};

    use super::*;

    const PLAYER: u64 = 70_101;

    /// The bytes of a string field `num` (t=8) or element (no token when `num` is `None`).
    fn text(num: Option<u64>, value: &str) -> Vec<u8> {
        let mut out = Vec::new();
        if let Some(num) = num {
            write_uleb((num << 4) | 8, &mut out);
        }
        write_uleb(value.len() as u64, &mut out);
        out.extend_from_slice(value.as_bytes());
        out
    }

    /// An int field `num` (t=0, zigzag).
    fn int(num: u64, value: i64) -> Vec<u8> {
        let mut out = Vec::new();
        write_uleb(num << 4, &mut out);
        write_uleb(zigzag(value), &mut out);
        out
    }

    /// A coordinate field `num` (t=C, three ints).
    fn coord(num: u64, value: [i32; 3]) -> Vec<u8> {
        let mut out = Vec::new();
        write_uleb((num << 4) | 0xC, &mut out);
        out.push(0x30);
        for v in value {
            write_uleb(zigzag(i64::from(v)), &mut out);
        }
        out
    }

    /// A vector's index token.
    fn index(i: u64) -> Vec<u8> {
        let mut out = Vec::new();
        write_uleb((i << 4) | 4, &mut out);
        out
    }

    /// The 0x3AC body of the one delta a flush of `service` gives.
    fn flushed(service: &mut DelveService) -> (Vec<u8>, Vec<ServiceChange>) {
        let data = &DelveData::builtin().world;
        let deltas = service.take_deltas();
        assert_eq!(deltas.len(), 1, "{deltas:?}");
        assert_eq!(deltas[0].entity, EntityId(41));
        let changes = deltas[0].changes.clone();
        (delta(data, &changes).unwrap().encode(), changes)
    }

    fn view(body: &[u8]) -> ComponentView<'_> {
        let view = ComponentView::parse_delta(0x3AC, body).unwrap();
        assert!(view.notes().is_empty(), "{:?}", view.notes());
        view
    }

    fn row(i: i64) -> SpawnRow {
        SpawnRow {
            prefab: format!("npc/delve/path/crab_blue_{i}"),
            tags: vec!["fragile".into(), format!("tier{i}")],
            tier: 1,
            killed: 0,
            total: 10 + i,
            boss: false,
        }
    }

    fn row_bytes(i: i64) -> Vec<u8> {
        let mut out = text(Some(0), &format!("npc/delve/path/crab_blue_{i}"));
        // f1: a whole string vector (kind 3), two elements, its reset at 0.
        out.extend([0xBE, 0x01, 0x28, 0x00]);
        out.extend(index(0));
        out.extend(text(None, "fragile"));
        out.extend(index(1));
        out.extend(text(None, &format!("tier{i}")));
        out.push(0x08);
        out.extend(int(2, 1));
        out.extend(int(4, 10 + i));
        out.push(0x1E);
        out
    }

    /// Each change the model makes goes out as the official form, byte for byte, and the 457
    /// schema's reader takes it back with exe.md's field numbers: an f1 append, a T.f6 op-1 entry,
    /// f17 replaced (13 rooms, f1 12), f0 appended at reset 13, f3 a `setall`. A run of ids from
    /// `next_run` stays whole while another thread draws.
    #[test]
    fn the_service_deltas_are_the_official_forms_and_ids_come_in_runs() {
        let state = ServiceState {
            tiers: vec![TierRecord {
                tier: 0,
                ..TierRecord::default()
            }],
            spawns: (0..13).map(row).collect(),
            ..ServiceState::default()
        };
        let mut service = DelveService::new(state);
        assert!(service.take_deltas().is_empty(), "no entity, no delta");
        service.set_entity(EntityId(41));
        assert!(service.take_deltas().is_empty(), "nothing changed");

        // f1 append: {f4 1, f11 the music}, reset@1 (exe.md f1; no f7, as the official append).
        service.state_mut().tiers.push(TierRecord {
            tier: 1,
            music: "Set_State_mus_biome_00".into(),
            ..TierRecord::default()
        });
        let (body, _) = flushed(&mut service);
        let mut want = vec![0xBE, 0x01, 0xAE, 0x02, 0x10, 0x14];
        want.extend(int(4, 1));
        want.extend(text(Some(11), "Set_State_mus_biome_00"));
        want.extend([0x1E, 0x08, 0x1E]);
        assert_eq!(body, want);
        let patch = view(&body).patch(0, 1).unwrap();
        assert_eq!(patch.count, 2);
        let [(1, Change::Replace(Val::Obj(tier)))] = patch.entries.as_slice() else {
            panic!("{patch:?}");
        };
        assert_eq!(tier.get(0, 4), Some(&Val::Int(1)));
        assert_eq!(
            tier.get(0, 11),
            Some(&Val::Str("Set_State_mus_biome_00".into()))
        );

        // T.f6 op 1: the player's DelvePlayerData, its key the zigzag of its id.
        let entered = 1_765_000_000_000;
        let data = service.state_mut().tiers[1].player_mut(EntityId(PLAYER));
        data.entered_ms = entered;
        (data.f7, data.f8, data.f9) = (66, 67, 295);
        data.f13 = 3;
        let (body, changes) = flushed(&mut service);
        let mut want = vec![0xBE, 0x01, 0xAE, 0x02];
        want.extend(index(1));
        want.extend([0xEE, 0x06, 0xAE, 0x01, 0x01]);
        write_uleb(zigzag(PLAYER as i64), &mut want);
        want.push(0x06);
        want.extend(PLAYER.to_le_bytes());
        want.push(0x26);
        want.extend(entered.to_le_bytes());
        // f7-f9, uints: wire 1, plain varints (FACT bytes, gap-1-12 §7: `42`, `43`, `a702`).
        want.extend([0x72, 0x42, 0x82, 0x01, 0x43, 0x92, 0x01, 0xA7, 0x02]);
        want.extend([0xD0, 0x01, 0x06, 0x1E, 0x04, 0x00, 0x1E, 0x08, 0x1E]);
        assert_eq!(body, want, "{changes:?}");
        let patch = view(&body).patch(0, 1).unwrap();
        let [(1, Change::Update(Val::Obj(tier)))] = patch.entries.as_slice() else {
            panic!("{patch:?}");
        };
        let Some(Val::Inserted(players)) = tier.get(0, 6) else {
            panic!("{tier:?}");
        };
        let [(key, Val::Obj(player))] = players.as_slice() else {
            panic!("{players:?}");
        };
        assert_eq!(*key, PLAYER);
        assert_eq!(player.get(0, 0), Some(&Val::I64(PLAYER as i64)));
        assert_eq!(player.get(0, 2), Some(&Val::I64(entered)));
        assert_eq!(player.get(0, 13), Some(&Val::Int(3)));

        // f17 whole: 13 rooms, f1 12.
        let room = |i: i32| Room {
            min: [16 * i, 40, -32],
            max: [16 * i + 15, 60, 31],
            id: i64::from(i) + 1,
            distance: i64::from(i) + 1,
            creature: "$DelvePathCreature_CrabBlue".into(),
            modifier: "$DelveCreatureMod_Placebo".into(),
            f6: String::new(),
            cleared: false,
        };
        service.state_mut().rooms = Rooms {
            rooms: (0..13).map(room).collect(),
            count: 12,
        };
        let (body, _) = flushed(&mut service);
        let mut want = vec![0xAE, 0x11, 0x3E, 0xAE, 0x0D, 0x00];
        for i in 0..13 {
            want.extend(index(i as u64));
            want.extend(coord(0, [16 * i, 40, -32]));
            want.extend(coord(1, [16 * i + 15, 60, 31]));
            want.extend(int(2, i64::from(i) + 1));
            want.extend(int(3, i64::from(i) + 1));
            want.extend(text(Some(4), "$DelvePathCreature_CrabBlue"));
            want.extend(text(Some(5), "$DelveCreatureMod_Placebo"));
            want.push(0x1E);
        }
        want.push(0x08);
        want.extend(int(1, 12));
        want.extend([0x1E, 0x1E]);
        assert_eq!(body, want);
        let Some(Val::Obj(f17)) = view(&body).get(0, 17) else {
            panic!("f17");
        };
        let Some(Val::List(read)) = f17.get(0, 0) else {
            panic!("{f17:?}");
        };
        assert_eq!(read.len(), 13);
        assert_eq!(f17.get(0, 1), Some(&Val::Int(12)));

        // f0 append: 13 more rows at reset 13, each {f0, f1, f2, f4} (f3 and f5 at defaults).
        service.state_mut().spawns.extend((13..26).map(row));
        let (body, _) = flushed(&mut service);
        let mut want = vec![0x3E, 0xAE, 0x1A, 0xD0, 0x01];
        for i in 13..26 {
            want.extend(index(i as u64));
            want.extend(row_bytes(i));
        }
        want.extend([0x08, 0x1E]);
        assert_eq!(body, want);
        let patch = view(&body).patch(0, 0).unwrap();
        assert_eq!(patch.count, 26);
        assert_eq!(patch.entries.len(), 13);
        let (13, Change::Replace(Val::Obj(first))) = &patch.entries[0] else {
            panic!("{patch:?}");
        };
        assert_eq!(first.get(0, 4), Some(&Val::Int(23)));

        // f3: setall [checkpoints {f0 5}, crowd {f0 0.25, f1 30.0}].
        service.state_mut().requirement = Some(Requirement::set_all(vec![
            Requirement::checkpoints(5),
            Requirement::crowd(0.25, 30.0),
        ]));
        let (body, _) = flushed(&mut service);
        let mut want = vec![0xAE, 0x03];
        want.extend(text(Some(0), "setall"));
        want.extend([0xAE, 0x01, 0x1E, 0x3E, 0xAE, 0x02, 0x00]);
        want.extend(index(0));
        want.extend(text(Some(0), "checkpoints"));
        want.extend([0xAE, 0x01, 0x1E, 0x00, 0x0A, 0x1E, 0x1E]);
        want.extend(index(1));
        want.extend(text(Some(0), "crowd"));
        want.extend([0xAE, 0x01, 0x1E, 0x04]);
        want.extend(0.25f32.to_le_bytes());
        want.push(0x14);
        want.extend(30.0f32.to_le_bytes());
        want.extend([0x1E, 0x1E, 0x08, 0x1E, 0x1E, 0x1E]);
        assert_eq!(body, want);
        // A node's second section reads as its parent's fields (binfab's tree docs), so the reader
        // notes them; it writes back to the same bytes.
        let read = ComponentView::parse_delta(0x3AC, &body).unwrap();
        assert_eq!(
            read.notes(),
            [Note::Mistyped { section: 0, num: 3 }, Note::ExtraSection(1)]
        );
        assert_eq!(binfab::encode_sections(read.sections()), body);
        let Some(Val::Obj(f3)) = read.get(0, 3) else {
            panic!("f3");
        };
        assert_eq!(f3.get(0, 0), Some(&Val::Str("setall".into())));
        assert!(!service.is_dirty());

        // The message frames the delta on the service's entity.
        let mut wrapped = UpdateBuilder::new();
        wrapped.push_raw(0x3AC, body);
        let data = &DelveData::builtin().world;
        let sent = ServiceDelta {
            entity: EntityId(41),
            changes: vec![ServiceChange::Requirement(Requirement::set_all(vec![
                Requirement::checkpoints(5),
                Requirement::crowd(0.25, 30.0),
            ]))],
        };
        let message = update(data, &sent).unwrap();
        assert_eq!(
            message,
            crate::protocol::entity_update(41, &[wrapped.bytes()])
        );

        // next_run(4): four ids in a row while another thread draws one at a time.
        let ids = EntityIds::new(1);
        let other = ids.clone();
        let drawing = std::thread::spawn(move || (0..20_000).map(|_| other.next()).collect());
        let runs: Vec<_> = (0..2_000).map(|_| ids.next_run(4)).collect();
        let singles: Vec<EntityId> = drawing.join().unwrap();
        let mut all: Vec<EntityId> = singles;
        for run in &runs {
            let got: Vec<EntityId> = run.iter().collect();
            let first = run.first().0;
            assert_eq!(got, (first..first + 4).map(EntityId).collect::<Vec<_>>());
            all.extend(got);
        }
        let drawn = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), drawn, "no id drawn twice");
    }

    /// A late joiner's 0x3AC (D4): the entry's state gives the entry's own bytes; a state past a
    /// tier start holds both records, the second's players, the requirement and the new
    /// scalars.
    #[test]
    fn a_late_joiners_entry_holds_what_the_others_hold() {
        let data = &DelveData::builtin().world;
        let order = libretrv_world::delves::DelveOrder::private(data, 23, Vec::new());
        let entry = ServiceState::entry(data, &order, 100.0, 1_000);
        assert_eq!(
            body(data, &entry).unwrap(),
            crate::protocol::delves::entry::service_body(data, &order, 100.0, 1_000)
        );
        let mut state = entry;
        let mut record = TierRecord {
            path_start_ms: 9_000,
            tier: 1,
            ..TierRecord::default()
        };
        record.player_mut(EntityId(PLAYER)).presence_ms = 1_500;
        state.tiers.push(record);
        state.requirement = Some(Requirement::post_boss_continue());
        state.scalars.deadline = 640.5;
        state.scalars.depth = 24;
        let bytes = body(data, &state).unwrap();
        let view = ComponentView::parse(data.services.delve_service.component, &bytes).unwrap();
        let Some(Val::List(tiers)) = view.field(1) else {
            panic!("no f1: {:?}", view.field(1));
        };
        assert_eq!(tiers.len(), 2);
        let Val::Obj(second) = &tiers[1] else {
            panic!("no record");
        };
        assert_eq!(second.get(0, 0), Some(&Val::I64(9_000)));
        assert!(second.get(0, 6).is_some());
        // T.f6 in the whole bigmap form: its token, H (1, kind 2), X X2 0, 01, the zigzag key.
        let mut players = vec![0xee, 0x06, 0xae, 0x01, 0x00, 0x00, 0x01];
        write_uleb(zigzag(PLAYER.cast_signed()), &mut players);
        assert!(
            bytes.windows(players.len()).any(|w| w == players),
            "{bytes:02x?}"
        );
        assert!(view.field(3).is_some());
        assert_eq!(view.field(14), Some(Val::F64(640.5)));
        assert_eq!(view.field(7), Some(Val::Int(24)));
    }
}
