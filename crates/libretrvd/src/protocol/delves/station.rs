//! The ready station's 0x3BE, portalservice's 0xAC, the own 0x37C and the lair prompt (D4; plan
//! D4, gap-2-4 §3, floors-boss-chest §6), in the official forms (OBSERVED conn 6, 10 and 18):
//!
//! - 0x3BE: s0 empty; s1 {f0 the members whole (int64), f1, f5, f7, f9}; s2 {f0 a timepoint {f0
//!   Unix ms}, f1, f2 a coordinate}; the fields given. The 457 schema holds no s2, which every
//!   station sent, so the body is written raw.
//! - portalservice 0xAC f0, a bigmap of `PortalRecord`: the new entries in the op-1 form {f0 the
//!   point, f1 the key}, the element tag's count the map's size after.
//! - The own 0x37C {f0 the region, f1 the one before}.
//! - `TELEPORT_TO_LAIR_PROMPT` (0x09782BCB), no fields (FACT handler FUN_1404413f0).

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawMessage};
use libretrv_content::binfab::{self, Element, Field, Object, Value};
use libretrv_content::varint::zigzag;
use libretrv_entity::{Delta, Obj, UpdateBuilder, Val};
use libretrv_world::EntityId;
use libretrv_world::delves::station::{StationPart, StationView};

const IN_SCHEMA: &str = "the station's fields are in the component schema, of their types";

/// The ready station's component (OBSERVED, registry index 479).
pub const STATION: u64 = 0x3BE;
/// The portal service's component (FACT, components.md).
pub const PORTALS: u64 = 0xAC;
/// The current zone ids, on the own entity (FACT, components.md).
pub const ZONES: u64 = 0x37C;

/// The component `part` writes, its wire and body; `None` for a net event alone and for the
/// portalservice's, which the host writes on its service ([`portals`]).
#[must_use]
pub fn component(part: &StationPart) -> Option<(u64, Vec<u8>)> {
    match part {
        StationPart::Station(view) => Some((STATION, station(view))),
        StationPart::Zone { now, was } => {
            let mut delta = Delta::new(ZONES).expect(IN_SCHEMA);
            delta
                .set(0, Val::Int(*now))
                .and_then(|delta| delta.set(1, Val::Int(*was)))
                .expect(IN_SCHEMA);
            Some((delta.wire(), delta.encode()))
        }
        StationPart::Portals { .. } | StationPart::LairPrompt => None,
    }
}

/// The message `part` sends; `None` for a component alone.
#[must_use]
pub fn net(entity: EntityId, part: &StationPart) -> Option<RawMessage> {
    let _ = entity;
    match part {
        StationPart::LairPrompt => Some(wire::TeleportToLairPrompt::default().to_raw()),
        _ => None,
    }
}

/// 0x3BE's body of `view` (module docs).
#[must_use]
pub fn station(view: &StationView) -> Vec<u8> {
    let int = |number: u64, value: i64| Field {
        number,
        value: Value::Varint(zigzag(value)),
    };
    let mut s1 = Vec::new();
    if let Some(members) = &view.members {
        let items = members
            .iter()
            .map(|member| Value::Fixed64(member.0))
            .collect();
        let value = Value::Vector {
            items,
            element: Element::Scalar(6),
            header_extra: 0,
        };
        s1.push(Field { number: 0, value });
    }
    if let Some(progress) = view.progress {
        let value = Value::Fixed32(progress.to_bits());
        s1.push(Field { number: 1, value });
    }
    s1.extend(view.pulses.map(|pulses| int(5, pulses)));
    s1.extend(view.depth.map(|depth| int(7, depth)));
    s1.extend(view.state.map(|state| int(9, state)));
    let mut s2 = Vec::new();
    if let Some(ms) = view.stamp_ms {
        let at = Field {
            number: 0,
            value: Value::Fixed64(ms.cast_unsigned()),
        };
        let value = Value::Object(Object { fields: vec![at] });
        s2.push(Field { number: 0, value });
    }
    s2.extend(view.players.map(|players| int(1, players)));
    if let Some(point) = view.destination {
        let items = point.map(|v| Value::Varint(zigzag(i64::from(v))));
        let value = Value::FixedArray {
            items: items.to_vec(),
            element: Element::Scalar(0),
        };
        s2.push(Field { number: 2, value });
    }
    binfab::encode_sections(&[
        Object::default(),
        Object { fields: s1 },
        Object { fields: s2 },
    ])
}

/// portalservice's 0xAC in a delve's entry: f0 `entries` (key, point), empty at the start
/// (OBSERVED 3 of 3; the hub's holds its portals, entry.md §2), a late joiner's those added since.
#[must_use]
pub fn portals_entry(entries: &[(u64, [f32; 3])]) -> Vec<u8> {
    // Written by hand: the entity crate writes a whole bigmap in the map form, the official
    // server in its own (H, X X2, then 01 key element each, then 04 00).
    let entries = entries.iter().map(|&(key, at)| {
        let point = at.map(|v| Value::Fixed32(v.to_bits()));
        let fields = vec![
            Field {
                number: 0,
                value: Value::FixedArray {
                    items: point.to_vec(),
                    element: Element::Scalar(4),
                },
            },
            Field {
                number: 1,
                value: Value::Fixed64(key),
            },
        ];
        (zigzag(key.cast_signed()), Value::Object(Object { fields }))
    });
    let map = Value::IntMap {
        entries: entries.collect(),
        element: Element::Composite(2),
        header_extra: [0, 0],
    };
    let f0 = Field {
        number: 0,
        value: map,
    };
    binfab::encode_sections(&[Object { fields: vec![f0] }])
}

/// A `PortalRecord`: f0 the point, f1 the key.
fn portal_record(key: u64, at: [f32; 3]) -> Obj {
    Obj::new()
        .with(0, Val::Floats(at.to_vec()))
        .with(1, Val::I64(key.cast_signed()))
}

/// `WORLD_ENTITY_UPDATE` of the portal service `service`: 0xAC f0's `entries` (key, point) added
/// in the op-1 form, `count` the map's size after (module docs).
#[must_use]
pub fn portals(service: u64, count: u64, entries: &[(u64, [f32; 3])]) -> RawMessage {
    let mut delta = Delta::new(PORTALS).expect(IN_SCHEMA);
    for &(key, at) in entries {
        delta
            .insert_entry(0, key, Val::Obj(portal_record(key, at)))
            .expect(IN_SCHEMA);
    }
    delta.map_count(0, count).expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push_delta(&delta);
    crate::protocol::entity_update(service, &[run.bytes()])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The station's, the portalservice's and the zone's bytes are the capture's forms (conn 6;
    /// our values in them).
    #[test]
    fn the_station_parts_are_the_official_forms() {
        let i64s = |v: i64| v.to_le_bytes();
        // The spawn: s1 f7 24, s2 f1 1.
        let spawn = StationView {
            depth: Some(24),
            players: Some(1),
            ..StationView::default()
        };
        assert_eq!(station(&spawn), [0x1e, 0x70, 0x30, 0x1e, 0x10, 0x02, 0x1e]);
        // Ready: s1 f9 1, s2 f2 (864, 224, 32).
        let ready = StationView {
            state: Some(1),
            destination: Some([864, 224, 32]),
            ..StationView::default()
        };
        let want = [
            0x1e, 0x90, 0x01, 0x02, 0x1e, 0x2c, 0x30, 0xc0, 0x0d, 0xc0, 0x03, 0x40, 0x1e,
        ];
        assert_eq!(station(&ready), want);
        // The use: s1 {f0 [player], f9 2}, s2 {f0 {f0 ms}}.
        let used = StationView {
            members: Some(vec![EntityId(4321)]),
            state: Some(2),
            stamp_ms: Some(1_765_000_000_123),
            ..StationView::default()
        };
        let mut want = vec![0x1e, 0x3e, 0x16, 0x00, 0x04];
        want.extend(i64s(4321));
        want.extend([0x08, 0x90, 0x01, 0x04, 0x1e, 0x2e, 0x06]);
        want.extend(i64s(1_765_000_000_123));
        want.extend([0x1e, 0x1e]);
        assert_eq!(station(&used), want);
        // A tick: s1 {f1, f5 1}, s2 {f0 {f0 ms}}.
        let tick = StationView {
            progress: Some(0.2636),
            pulses: Some(1),
            stamp_ms: Some(7),
            ..StationView::default()
        };
        let mut want = vec![0x1e, 0x14];
        want.extend(0.2636_f32.to_le_bytes());
        want.extend([0x50, 0x02, 0x1e, 0x2e, 0x06]);
        want.extend(i64s(7));
        want.extend([0x1e, 0x1e]);
        assert_eq!(station(&tick), want);

        // portalservice: two op-1 entries, the count 4 (the second tier start's).
        let message = portals(
            5,
            4,
            &[(100, [1.0, 2.0, 3.0]), (5_101, [865.5, 224.0, 32.5])],
        );
        let raw = message.encode().unwrap();
        let entry = |key: i64, at: [f32; 3]| {
            let mut out = vec![0x01];
            libretrv_content::varint::write_uleb(zigzag(key), &mut out);
            out.extend([0x0c, 0x34]);
            at.iter().for_each(|v| out.extend(v.to_le_bytes()));
            out.push(0x16);
            out.extend(i64s(key));
            out.push(0x1e);
            out
        };
        let mut body = vec![0x6e, 0xae, 0x04];
        body.extend(entry(100, [1.0, 2.0, 3.0]));
        body.extend(entry(5_101, [865.5, 224.0, 32.5]));
        body.extend([0x04, 0x00, 0x1e]);
        let mut portals_bytes = vec![0xac, 0x01, body.len() as u8];
        portals_bytes.extend(&body);
        assert!(
            raw.windows(portals_bytes.len()).any(|w| w == portals_bytes),
            "{raw:02x?}"
        );

        // The entry's: f0 an empty bigmap; a late joiner's its entries.
        assert_eq!(
            portals_entry(&[]),
            [0x6e, 0x2e, 0x00, 0x00, 0x04, 0x00, 0x1e]
        );
        let mut want = vec![0x6e, 0xae, 0x01, 0x00, 0x00];
        want.extend(&entry(100, [1.0, 2.0, 3.0]));
        want.extend([0x04, 0x00, 0x1e]);
        assert_eq!(portals_entry(&[(100, [1.0, 2.0, 3.0])]), want);

        // The own zones: (1, 0).
        let (wire, body) = component(&StationPart::Zone { now: 1, was: 0 }).unwrap();
        assert_eq!((wire, body), (ZONES, vec![0x00, 0x02, 0x10, 0x00, 0x1e]));
        let prompt = net(EntityId(1), &StationPart::LairPrompt).unwrap();
        assert_eq!(prompt.type_id, 0x0978_2BCB);
    }
}
