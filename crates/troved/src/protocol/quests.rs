//! The Cursed Skulls' quests (`trove_world::skulls`): the assault quest a totem names, an entity
//! no prefab holds (FACT, the install's dumps), spawned whole beside its totem, and its changes.
//! The client follows the totem's 0x166 s1 f0 to it, takes its 0xC0 and asks its 0xEE whether it
//! may start, before it sends the Loot key's interaction or takes a hit (FACT, `FUN_14082d200`,
//! `FUN_1408287a0`). The forms are the official ones (OBSERVED, 21 of 21 totems in five captures
//! of three builds); the fields' meanings UNKNOWN unless marked.
//!
//! The HUD lists a quest inside its region from its wave, s1 f3 and the wave's statuses (FACT,
//! `FUN_1403c7490`, `FUN_140820600`); the official start's time, direction and its copy of the
//! totem's mask (0xEE s0.4 to s0.6, the last 209, OBSERVED), and the player's objectives, are on no
//! path of the line and are left out. The totem's own 0x0A f11 goes to 0 with its waves, so the
//! client's hits pass a started totem (FACT, the pair test; INFERRED, that its collider follows),
//! and back to the prefab's at a wipe (INFERRED, as the quest's copy holds it).

use trove_codec::generated::exe_103_457 as wire;
use trove_codec::{Message, RawField, RawMessage, RawValue};
use trove_content::binfab::{Field, Object, Value, encode_sections};
use trove_content::varint::zigzag;
use trove_entity::{Body, Delta, EntityBuilder, Obj, UpdateBuilder, Val, wires};
use trove_world::skulls::Stage;
use trove_world::tower::FloorQuest;

use super::entities::{cell_fields, entity_update, transform};
use super::events::action_event;
use crate::world::net_event::{self, Param};

/// The kind byte of a quest's entity, its totem's (OBSERVED; FACT, the totem's prefab).
const QUEST_KIND_BYTE: u8 = 0x4e;

/// The quest controller.
const CONTROLLER: u64 = 0xc0;

/// The quest's region's shape, 0xC0 f9 f2: 2, an upright cylinder of radius 35.2 around f9 f3, the
/// official assault quests' (OBSERVED, 19 of 21, the shadow lair's among them; FACT the radius).
const REGION_SHAPE: i64 = 2;

/// A Pinnacle's region's shape: 5, a box from the cell f9 f0 to the cell f9 f1 (OBSERVED 103-463
/// capture 2026-11-14, 6 of 6; FACT, shapes 4 to 6 are the box between f0 and f1,
/// `FUN_14082c280`).
const BOX_SHAPE: i64 = 5;

/// A Pinnacle's quest's s1 f2 in place of [`RADIUS`] (OBSERVED 103-463 capture 2026-11-14, 6 of
/// 6).
const PINNACLE_RADIUS: f32 = 128.0;

/// The assault quest: section 0 field 0 its trigger's prefab, 2 its cell; section 1 field 0 its
/// waves, 1 the current one, below 0 before its start and after its end (FACT, the client takes
/// the Loot key only then, `FUN_1403c66c0`), 3 false once its fight is on (the line's "Fight off
/// waves of enemies!" rather than "Quickly return to the fight!"), and 11 each wave's statuses,
/// `{0: [{0: mob, 1: died}]}`, of which the line counts the current wave's (FACT, `FUN_140821030`).
const ASSAULT: u64 = 0xee;

/// The totem's sign, field 2 true while its waves run (OBSERVED at the official start).
const SIGN: u64 = 0xce;

/// What every official assault quest carried (OBSERVED): its radius, its circle's particle, and
/// the texts it shows to start, while it runs and away from it (FACT names, quests.binfab).
const RADIUS: f32 = 18.0;
const CIRCLE: &str = "Particles/gameplay_quest_assault_radius_lrg_01.pkfx";
const TEXTS: [(u64, &str); 3] = [
    (7, "$Quest_ActivateSkulls"),
    (8, "$Quest_Assault_Active"),
    (9, "$Quest_OutOfRange"),
];

/// The quest's tag, 0xD4 f0 (OBSERVED).
const TAG: &str = "assaultquest";

const IN_SCHEMA: &str = "the quest's fields are in the component schema, of their types";

/// `WORLD_SPAWN_ENTITY {0: quest, 1: entity, 3/4/5: cell}`: the quest of the totem at the cell
/// `at`, of the prefab `trigger`, with its `waves`' mobs' prefabs, not started. The entity is of
/// kind 0x4E with its own section {0: "", 2: 2}, its transform at the cell, its controller, its
/// assault quest, its team and its tag, in the official order; the controller has the region; map
/// marks, chests and the components after its tag are left out (ours: the client's check reads
/// none, FACT `FUN_14082d200`). A Pinnacle's, of its floor's `titan`, has the floor's text in s1
/// f8, s1 f2 128 and no circle, and its region a box of the floor's size over the arena: centred
/// on the cell across, from the floor under it up (OBSERVED 103-463 capture 2026-11-14, 6 of 6;
/// ours, where the box stands). Its vault (0xC0 f14) and completion portals (0x17E) are left out:
/// their fields' values are not read yet.
#[must_use]
pub fn quest_spawn(
    quest: u64,
    trigger: &str,
    at: [i32; 3],
    waves: &[Vec<String>],
    titan: Option<&FloorQuest>,
) -> RawMessage {
    let own = encode_sections(&[Object {
        fields: vec![
            Field {
                number: 0,
                value: Value::Bytes(b""),
            },
            Field {
                number: 2,
                value: Value::Varint(zigzag(2)),
            },
        ],
    }]);
    #[allow(clippy::cast_precision_loss)]
    let position = at.map(|v| v as f32);
    let item = |mob: &String| Val::Obj(Obj::new().with(0, Val::Str(mob.clone())));
    let waves = waves.iter().zip(0..).map(|(mobs, index)| {
        let mobs = Val::List(mobs.iter().map(item).collect());
        (index, Val::Obj(Obj::new().with(0, mobs)))
    });
    let mut assault = Body::new(ASSAULT).expect(IN_SCHEMA);
    let mut fields = vec![
        (0, 0, Val::Str(trigger.to_owned())),
        (0, 1, Val::Str(String::new())),
        (0, 2, Val::Ints(at.map(i64::from).to_vec())),
        (1, 0, Val::Map(waves.collect())),
    ];
    match titan {
        Some(_) => fields.push((1, 2, Val::F32(PINNACLE_RADIUS))),
        None => fields.extend([
            (1, 2, Val::F32(RADIUS)),
            (1, 4, Val::Str(CIRCLE.to_owned())),
        ]),
    }
    let texts = TEXTS.map(|(num, text)| {
        let text = titan.filter(|_| num == 8).map_or(text, |titan| &titan.text);
        (1, num, Val::Str(text.to_owned()))
    });
    for (section, num, value) in fields.into_iter().chain(texts) {
        assault.set_in(section, num, value).expect(IN_SCHEMA);
    }
    let mut tags = Body::new(0xd4).expect(IN_SCHEMA);
    tags.set(0, Val::List(vec![Val::Str(TAG.to_owned())]))
        .expect(IN_SCHEMA);
    let mut controller = Body::new(CONTROLLER).expect(IN_SCHEMA);
    let region = match titan {
        Some(titan) => {
            let [x, y, z] = at;
            let [width, height, depth] = titan.size;
            let low = [x - width / 2, y - 1, z - depth / 2];
            let high = [low[0] + width, low[1] + height, low[2] + depth];
            let cell = |cell: [i32; 3]| Val::Ints(cell.map(i64::from).to_vec());
            let region = Obj::new().with(0, cell(low)).with(1, cell(high));
            region.with(2, Val::Int(BOX_SHAPE))
        }
        None => {
            let region = Obj::new().with(2, Val::Int(REGION_SHAPE));
            region.with(3, Val::Floats(position.to_vec()))
        }
    };
    controller.set(9, Val::Obj(region)).expect(IN_SCHEMA);
    let mut entity = EntityBuilder::new(QUEST_KIND_BYTE, quest.cast_signed());
    entity
        .push_raw(0x00, own)
        .push(&transform(position, None, None))
        .push(&controller)
        .push(&assault)
        .push_default(0x0c)
        .expect(IN_SCHEMA)
        .push(&tags);
    let mut fields = vec![
        RawField::new(0, RawValue::Varint(quest)),
        RawField::bytes(1, entity.assemble()),
    ];
    fields.extend(cell_fields(3, position));
    RawMessage {
        type_id: wire::WorldSpawnEntity::TYPE_ID,
        fields,
    }
}

/// The frame of the change of the quest `quest` of the totem `totem` to `stage`:
/// `WORLD_ENTITY_UPDATE` of the quest's 0xEE s1 f1, the wave or -1, then of the totem's rigid body,
/// 0x0A f11 0 while a wave runs, else `armed`, its prefab's ([`trove_world::skulls::armed_mask`];
/// none without one), and its sign, 0xCE f2 true while a wave runs; once it ended, of the quest
/// alone, 0xC0 f12 true before the -1 (OBSERVED: s1 f1 0, the mask's 0 and the sign's true in the
/// first wave's frame, s1 f1 1 at the next, 0xC0 f12 and -1 at the end). A wipe's -1, mask and
/// false are ours (FACT, the client takes the Loot key again at -1). A wave's statuses go with it,
/// deaths' alone (`statuses`), and the end itself is first `QuestRewardsGranted (vec3f)` on the
/// quest (OBSERVED).
#[must_use]
pub fn quest_change(quest: u64, totem: u64, stage: &Stage, armed: Option<i64>) -> Vec<RawMessage> {
    let wave = match stage {
        Stage::Wave { index, .. } => i64::try_from(*index).ok(),
        Stage::Waiting | Stage::Killed { .. } | Stage::Ended { .. } => None,
    };
    let current = wave.unwrap_or(-1);
    let mut frame = Vec::new();
    let mut run = UpdateBuilder::new();
    if let Stage::Ended { granted } = stage {
        let event = net_event::QUEST_REWARDS_GRANTED;
        let component = net_event::QUEST_CONTROLLER_COMPONENT;
        let rewards = granted.map(|at| action_event(quest, event, &[Param::Vec3f(at)], component));
        frame.extend(rewards);
        let mut controller = Delta::new(CONTROLLER).expect(IN_SCHEMA);
        controller.set(12, Val::Bool(true)).expect(IN_SCHEMA);
        run.push_delta(&controller);
    }
    let mut assault = Delta::new(ASSAULT).expect(IN_SCHEMA);
    if !matches!(stage, Stage::Killed { .. }) {
        assault.set_in(1, 1, Val::Int(current)).expect(IN_SCHEMA);
    }
    statuses(&mut assault, stage);
    run.push_delta(&assault);
    frame.push(entity_update(quest, &[run.bytes()]));
    if matches!(stage, Stage::Killed { .. } | Stage::Ended { .. }) {
        return frame;
    }
    let mut shown = UpdateBuilder::new();
    if let Some(armed) = armed {
        let mut body = Delta::new(wires::RIGID_BODY).expect(IN_SCHEMA);
        let mask = if wave.is_some() { 0 } else { armed };
        body.set(11, Val::Int(mask)).expect(IN_SCHEMA);
        shown.push_delta(&body);
    }
    let mut sign = Delta::new(SIGN).expect(IN_SCHEMA);
    sign.set(2, Val::Bool(wave.is_some())).expect(IN_SCHEMA);
    shown.push_delta(&sign);
    frame.push(entity_update(totem, &[shown.bytes()]));
    frame
}

/// What `stage` sets of the quest's statuses (OBSERVED, boom; the official f3 came 0.2 to 1.2 s
/// after the start): at a wave, s1 f3 false and its entry of f11 replaced by its mobs'; at deaths,
/// theirs set in place. An entry is an object holding the vector at field 0, and the map's count
/// its size, the wave's index and one (the client uses no count of a map, FACT).
fn statuses(assault: &mut Delta, stage: &Stage) {
    let entry = |vector| Val::Obj(Obj::new().with(0, vector));
    let status = |&(mob, died): &(trove_world::EntityId, bool)| {
        let mut status = Obj::new().with(0, Val::I64(mob.0.cast_signed()));
        if died {
            status.put(0, 1, Val::Bool(true));
        }
        Val::Obj(status)
    };
    let key = match stage {
        Stage::Wave { index, mobs } => {
            assault.set_in(1, 3, Val::Bool(false)).expect(IN_SCHEMA);
            // The entry's wrapper has no schema class, so an empty vector in it would go with an
            // int element tag, which the vector reader refuses (encoding.md section 3.1). An empty
            // wave, which ends at the next look, keeps the entry it had until then.
            if mobs.is_empty() {
                return;
            }
            let key = *index as u64;
            let statuses = entry(Val::List(mobs.iter().map(status).collect()));
            assault.insert_entry(11, key, statuses).expect(IN_SCHEMA);
            key
        }
        Stage::Killed {
            index,
            count,
            places,
        } => {
            let died = Val::Obj(Obj::new().with(1, Val::Bool(true)));
            let items = places.iter().map(|&at| (at as u64, died.clone())).collect();
            let count = *count as u64;
            let (key, statuses) = (*index as u64, entry(Val::Elements { count, items }));
            assault.patch_entry(11, key, statuses).expect(IN_SCHEMA);
            key
        }
        Stage::Waiting | Stage::Ended { .. } => return,
    };
    assault.map_count(11, key + 1).expect(IN_SCHEMA);
}
