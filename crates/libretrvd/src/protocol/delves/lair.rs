//! The lair's wire items: 0xC0, 0xEE, 0x166, the trigger's 0x02, 0x0A and 0xCE, the boss's 0xD4
//! append and `QuestRewardsGranted` (D3b; gap-1-2 §6-7, gap-1-3 §3). Service 6's 0xC6 entry goes
//! through the host, which knows the service ([`crate::protocol::world_quests_done`]).
//!
//! - 0xC0 whole (conn 6 fr 4648): f9 QuestRegion {f0/f1 the 64-aligned block, f2 5, f3 P, f4 `[5]`,
//!   f5 a UUID}, f10 10, f12, f14 [], f15 = f16 `poi/red_x`, f17 false, f18 false, f20, f21
//!   `delve_boss_<boss>`, f22 false, f23 []; f13 false in the awake form (D9). Its changes f12 and
//!   f20 alone (OBSERVED).
//! - 0xEE whole: s0 {f0 the trigger's prefab, f1 "", f2 the live trigger's cell or INT_MAX ×3, f4,
//!   f5, f6 (−1.0, 0, 0 before the fight), f7 −1.0, f8 []}, s1 {f0 {0: {f0 [{f0 boss}], f1 [], f2
//!   −1}}, f1 the wave, f2 128.0, f3, f4-f6 "", f7-f9 the texts, f10 false, f11 the statuses, f12 2,
//!   f13 false, f14 false} (OBSERVED). The statuses' entry is an object holding the vector at f0,
//!   as the Cursed Skulls' (`protocol::quests`).
//! - The trigger's 0x02 {f22 1.0, f23 −1, f24, f25 0}, 0x166 s1 f0 the controller, 0x0A f11 and
//!   0xCE f2 (OBSERVED).

use libretrv_codec::RawMessage;
use libretrv_entity::{Delta, Obj, Val, wires};
use libretrv_world::EntityId;
use libretrv_world::delves::lair::{AssaultChange, AssaultView, LairPart, QuestView};

use crate::protocol::events::action_event;
use crate::world::net_event::{self, Param};

const IN_SCHEMA: &str = "the lair's fields are in the component schema, of their types";

/// The quest controller (FACT, components.md).
pub const CONTROLLER: u64 = 0xC0;
/// The assault quest (FACT, components.md).
pub const ASSAULT: u64 = 0xEE;
/// A trigger's link to its quest (OBSERVED, registry index 179).
pub const QUEST_LINK: u64 = 0x166;
/// The sign text (FACT, components.md).
pub const SIGN: u64 = 0xCE;

/// No trigger: s0 f2 INT_MAX ×3 (OBSERVED).
const NO_TRIGGER: [i64; 3] = [i32::MAX as i64; 3];

/// The component `part` writes, its wire and body; `None` for a net event alone.
#[must_use]
pub fn component(part: &LairPart) -> Option<(u64, Vec<u8>)> {
    let delta = match part {
        LairPart::Quest(view) => quest(view),
        LairPart::QuestFlags { done, running } => {
            let mut delta = Delta::new(CONTROLLER).expect(IN_SCHEMA);
            for (num, value) in [(12, done), (20, running)] {
                if let Some(value) = value {
                    delta.set(num, Val::Bool(*value)).expect(IN_SCHEMA);
                }
            }
            delta
        }
        LairPart::Assault(view) => assault(view),
        LairPart::AssaultChange(change) => assault_change(change),
        LairPart::TriggerHealth { dead } => {
            let mut delta = Delta::new(wires::HEALTH).expect(IN_SCHEMA);
            let fields = [
                (22, Val::F64(1.0)),
                (23, Val::I64(-1)),
                (24, Val::I64(i64::from(*dead))),
                (25, Val::I64(0)),
            ];
            for (num, value) in fields {
                delta.set(num, value).expect(IN_SCHEMA);
            }
            delta
        }
        LairPart::Link(controller) => {
            let mut delta = Delta::new(QUEST_LINK).expect(IN_SCHEMA);
            let id = Val::I64(controller.0.cast_signed());
            delta.set_in(1, 0, id).expect(IN_SCHEMA);
            delta
        }
        LairPart::TagAppended { count, tag } => {
            let mut delta = Delta::new(wires::TAGS).expect(IN_SCHEMA);
            let at = count.saturating_sub(1);
            (delta.set_index(1, *count, at, Val::Str(tag.clone()))).expect(IN_SCHEMA);
            delta
        }
        LairPart::Mask(mask) => {
            let mut delta = Delta::new(wires::RIGID_BODY).expect(IN_SCHEMA);
            delta.set(11, Val::Int(*mask)).expect(IN_SCHEMA);
            delta
        }
        LairPart::Hidden(hidden) => {
            let mut delta = Delta::new(SIGN).expect(IN_SCHEMA);
            delta.set(2, Val::Bool(*hidden)).expect(IN_SCHEMA);
            delta
        }
        LairPart::Rewards(_) | LairPart::Done { .. } | LairPart::DailyReset => return None,
    };
    Some((delta.wire(), delta.encode()))
}

/// The net event `part` on `entity`; `None` for a component alone (and for the quest service's
/// entry, which the host writes).
#[must_use]
pub fn net(entity: EntityId, part: &LairPart) -> Option<RawMessage> {
    if *part == LairPart::DailyReset {
        let reset = net_event::ON_DAILY_RESET;
        return Some(crate::protocol::npc_store_event(entity.0, reset, ""));
    }
    let LairPart::Rewards(at) = part else {
        return None;
    };
    let event = net_event::QUEST_REWARDS_GRANTED;
    let component = net_event::QUEST_CONTROLLER_COMPONENT;
    Some(action_event(
        entity.0,
        event,
        &[Param::Vec3f(*at)],
        component,
    ))
}

fn cell(cell: [i32; 3]) -> Val {
    Val::Ints(cell.map(i64::from).to_vec())
}

/// 0xC0 whole (module docs).
fn quest(view: &QuestView) -> Delta {
    let (low, high) = view.region;
    let region = Obj::new()
        .with(0, cell(low))
        .with(1, cell(high))
        .with(2, Val::Int(view.shape))
        .with(3, Val::Floats(view.point.to_vec()))
        .with(4, Val::List(vec![Val::Int(view.shape)]))
        .with(5, Val::Str(view.uuid.clone()));
    let mut fields = vec![
        (9, Val::Obj(region)),
        (10, Val::Int(view.f10)),
        (12, Val::Bool(view.done)),
    ];
    if view.awake {
        fields.push((13, Val::Bool(false)));
    }
    fields.extend([
        (14, Val::List(Vec::new())),
        (15, Val::Str(view.poi.clone())),
        (16, Val::Str(view.poi.clone())),
        (17, Val::Bool(false)),
        (18, Val::Bool(false)),
        (20, Val::Bool(view.running)),
        (21, Val::Str(view.quest.clone())),
        (22, Val::Bool(false)),
        (23, Val::List(Vec::new())),
    ]);
    let mut delta = Delta::new(CONTROLLER).expect(IN_SCHEMA);
    for (num, value) in fields {
        delta.set(num, value).expect(IN_SCHEMA);
    }
    delta
}

/// 0xEE whole (module docs).
fn assault(view: &AssaultView) -> Delta {
    let (at, toward, mask) = view.started.unwrap_or((-1.0, [0.0; 3], 0));
    let item = Val::Obj(Obj::new().with(0, Val::Str(view.boss.clone())));
    let wave = Obj::new()
        .with(0, Val::List(vec![item]))
        .with(1, Val::List(Vec::new()))
        .with(2, Val::Int(-1));
    let trigger = view
        .cell
        .map_or_else(|| Val::Ints(NO_TRIGGER.to_vec()), cell);
    let [activate, name, away] = &view.texts;
    let fields = [
        (0, 0, Val::Str(view.trigger.clone())),
        (0, 1, Val::Str(String::new())),
        (0, 2, trigger),
        (0, 4, Val::F64(at)),
        (0, 5, Val::Floats(toward.to_vec())),
        (0, 6, Val::Int(mask)),
        (0, 7, Val::F64(-1.0)),
        (0, 8, Val::List(Vec::new())),
        (1, 0, Val::Map(vec![(0, Val::Obj(wave))])),
        (1, 1, Val::Int(view.wave)),
        (1, 2, Val::F32(view.radius)),
        (1, 3, Val::Bool(view.waiting)),
        (1, 4, Val::Str(String::new())),
        (1, 5, Val::Str(String::new())),
        (1, 6, Val::Str(String::new())),
        (1, 7, Val::Str(activate.clone())),
        (1, 8, Val::Str(name.clone())),
        (1, 9, Val::Str(away.clone())),
        (1, 10, Val::Bool(false)),
        (1, 12, Val::Int(view.f12)),
        (1, 13, Val::Bool(false)),
        (1, 14, Val::Bool(false)),
    ];
    let mut delta = Delta::new(ASSAULT).expect(IN_SCHEMA);
    for (section, num, value) in fields {
        delta.set_in(section, num, value).expect(IN_SCHEMA);
    }
    if !view.statuses.is_empty() {
        let statuses = view.statuses.iter().map(|&(mob, died)| status(mob, died));
        let entry = Val::Obj(Obj::new().with(0, Val::List(statuses.collect())));
        delta.insert_entry(11, 0, entry).expect(IN_SCHEMA);
        delta.map_count(11, 1).expect(IN_SCHEMA);
    }
    delta
}

/// A wave status: {0: the mob, 1: died} (the Cursed Skulls' form, `protocol::quests`).
fn status(mob: EntityId, died: bool) -> Val {
    let mut status = Obj::new().with(0, Val::I64(mob.0.cast_signed()));
    if died {
        status.put(0, 1, Val::Bool(true));
    }
    Val::Obj(status)
}

/// 0xEE in part (module docs; gap-1-2 §6.2).
fn assault_change(change: &AssaultChange) -> Delta {
    let mut delta = Delta::new(ASSAULT).expect(IN_SCHEMA);
    match change {
        AssaultChange::Cell(at) => {
            let trigger = at.map_or_else(|| Val::Ints(NO_TRIGGER.to_vec()), cell);
            delta.set_in(0, 2, trigger).expect(IN_SCHEMA);
        }
        AssaultChange::Started {
            at,
            toward,
            mask,
            boss,
        } => {
            delta
                .set_in(0, 4, Val::F64(*at))
                .and_then(|d| d.set_in(0, 5, Val::Floats(toward.to_vec())))
                .and_then(|d| d.set_in(0, 6, Val::Int(*mask)))
                .and_then(|d| d.set_in(1, 1, Val::Int(0)))
                .expect(IN_SCHEMA);
            let entry = Val::Obj(Obj::new().with(0, Val::List(vec![status(*boss, false)])));
            delta.insert_entry(11, 0, entry).expect(IN_SCHEMA);
            delta.map_count(11, 1).expect(IN_SCHEMA);
        }
        AssaultChange::Fighting => {
            delta.set_in(1, 3, Val::Bool(false)).expect(IN_SCHEMA);
        }
        AssaultChange::Ended { fighting } => {
            delta
                .set_in(0, 2, Val::Ints(NO_TRIGGER.to_vec()))
                .and_then(|d| d.set_in(1, 1, Val::Int(-1)))
                .expect(IN_SCHEMA);
            if *fighting {
                delta.set_in(1, 3, Val::Bool(false)).expect(IN_SCHEMA);
            }
            let died = Val::Obj(Obj::new().with(1, Val::Bool(true)));
            let items = vec![(0, died)];
            let entry = Val::Obj(Obj::new().with(0, Val::Elements { count: 1, items }));
            delta.patch_entry(11, 0, entry).expect(IN_SCHEMA);
            delta.map_count(11, 1).expect(IN_SCHEMA);
        }
    }
    delta
}

#[cfg(test)]
mod tests {
    use libretrv_content::binfab;

    use super::*;

    /// Every part writes a body the delta grammar reads to its end, of the component it names;
    /// the whole 0xC0 and 0xEE hold the controller's observed fields; the service entry is the
    /// host's.
    #[test]
    fn the_lair_parts_encode_as_observed() {
        let view = QuestView {
            region: ([128, 64, -448], [192, 128, -384]),
            shape: 5,
            point: [161.0, 71.0, -415.0],
            uuid: "671b38c7-a76f-47e9-be3a-23530fb1f9b0".to_owned(),
            f10: 10,
            poi: "poi/red_x".to_owned(),
            quest: "delve_boss_generic_wight_king_boss".to_owned(),
            done: false,
            running: true,
            awake: true,
        };
        let assault = AssaultView {
            trigger: "quest_assault_trigger_delve".to_owned(),
            cell: Some([161, 71, -415]),
            started: None,
            boss: "npc/delve/boss/generic/wight_king_boss".to_owned(),
            wave: -1,
            radius: 128.0,
            waiting: true,
            texts: [
                "$Quest_ActivateSkulls".to_owned(),
                "$npc_delve_boss_generic_wight_king_boss".to_owned(),
                "$Quest_OutOfRange".to_owned(),
            ],
            statuses: vec![(EntityId(7), false)],
            f12: 2,
        };
        let boss = EntityId(9);
        let parts = [
            LairPart::Quest(Box::new(view)),
            LairPart::QuestFlags {
                done: Some(true),
                running: Some(false),
            },
            LairPart::Assault(Box::new(assault)),
            LairPart::AssaultChange(AssaultChange::Cell(None)),
            LairPart::AssaultChange(AssaultChange::Started {
                at: 230.6,
                toward: [0.0, 0.0, 1.0],
                mask: 209,
                boss,
            }),
            LairPart::AssaultChange(AssaultChange::Fighting),
            LairPart::AssaultChange(AssaultChange::Ended { fighting: true }),
            LairPart::TriggerHealth { dead: false },
            LairPart::Link(EntityId(101_511)),
            LairPart::TagAppended {
                count: 12,
                tag: "noloot".to_owned(),
            },
            LairPart::Mask(0),
            LairPart::Hidden(true),
        ];
        let wires = [
            0xC0, 0xC0, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE, 0x02, 0x166, 0xD4, 0x0A, 0xCE,
        ];
        for (part, wire) in parts.iter().zip(wires) {
            let (got, body) = component(part).expect("a component");
            assert_eq!(got, wire, "{part:?}");
            let doc = binfab::parse_sections_delta(&body);
            assert!(doc.is_complete(), "{part:?}: {doc}");
        }
        let (_, quest) = component(&parts[0]).unwrap();
        let doc = binfab::parse_sections_delta(&quest);
        let root = doc.root().unwrap();
        assert_eq!(root.str(21), Some("delve_boss_generic_wight_king_boss"));
        assert_eq!(root.str(15), Some("poi/red_x"));
        assert!(root.get(13).is_some(), "the awake form's f13");
        let (_, whole) = component(&parts[2]).unwrap();
        let doc = binfab::parse_sections_delta(&whole);
        assert_eq!(doc.sections.len(), 2);
        assert_eq!(doc.sections[0].str(0), Some("quest_assault_trigger_delve"));
        assert_eq!(doc.sections[1].str(7), Some("$Quest_ActivateSkulls"));
        let rewards = LairPart::Rewards([162.5, 71.0, -414.5]);
        assert!(component(&rewards).is_none());
        let message = net(EntityId(101_511), &rewards).expect("a net event");
        assert!(!message.fields.is_empty());
        let done = LairPart::Done {
            cell: [161, 71, -415],
            shape: 5,
            count: 1,
        };
        assert!(component(&done).is_none() && net(EntityId(1), &done).is_none());
    }
}
