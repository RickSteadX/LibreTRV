//! The Cursed Skulls' quests (`libretrv_world::skulls`): the assault quest a totem names, an entity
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

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawField, RawMessage, RawValue};
use libretrv_content::binfab::{Element, Field, Object, Value, encode_object, encode_sections};
use libretrv_content::varint::zigzag;
use libretrv_entity::{Body, Delta, EntityBuilder, Obj, UpdateBuilder, Val, wires};
use std::time::Instant;

use libretrv_world::dungeons::Spot;
use libretrv_world::invasions::{InvasionChange, InvasionQuest};
use libretrv_world::kill_quests::{KillQuest, Objective, QuestRole, SWARM_TAG};
use libretrv_world::skulls::Stage;
use libretrv_world::tower::FloorQuest;
use libretrv_world::world_quests::Swarm;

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
/// capture, 6 of 6; FACT, shapes 4 to 6 are the box between f0 and f1,
/// `FUN_14082c280`).
const BOX_SHAPE: i64 = 5;

/// A Pinnacle's quest's s1 f2 in place of [`RADIUS`] (OBSERVED 103-463 capture, 6 of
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

/// What a room's totem's quest shows ([`quest_spawn`]): its name (0xC0 f21, OBSERVED on the
/// official quests; [`libretrv_world::world_quests`]), its waves' mobs' prefabs and a Pinnacle's
/// text and region.
#[derive(Debug, Clone, Copy)]
pub struct Assaulted<'a> {
    /// Its name.
    pub name: Option<&'a str>,
    /// Its waves' mobs' prefabs.
    pub waves: &'a [Vec<String>],
    /// A Pinnacle's text and region.
    pub titan: Option<&'a FloorQuest>,
}

/// `WORLD_SPAWN_ENTITY {0: quest, 1: entity, 3/4/5: cell}`: the quest of the totem at the cell
/// `at`, of the prefab `trigger`, as `shown`, not started, its parts in the official order (ours
/// what is left out: the client's check reads none, FACT `FUN_14082d200`); a Pinnacle's region a
/// box over its arena (OBSERVED 103-463 capture, 6 of 6).
#[must_use]
pub fn quest_spawn(quest: u64, trigger: &str, at: [i32; 3], shown: &Assaulted<'_>) -> RawMessage {
    let Assaulted { name, waves, titan } = *shown;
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
    let position = at.map(|v| v as f32);
    let assault = assault(trigger, at, waves, titan);
    let tags = assault_tags();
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
    if let Some(name) = name {
        controller
            .set(21, Val::Str(name.to_owned()))
            .expect(IN_SCHEMA);
    }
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

/// The assault objective of the totem of the prefab `trigger` at the cell `at` with its `waves`'
/// mobs' prefabs, not started (module docs); a Pinnacle's radius and text its own.
fn assault(trigger: &str, at: [i32; 3], waves: &[Vec<String>], titan: Option<&FloorQuest>) -> Body {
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
    assault
}

/// An assault quest's tags, 0xD4.
fn assault_tags() -> Body {
    let mut tags = Body::new(0xd4).expect(IN_SCHEMA);
    tags.set(0, Val::List(vec![Val::Str(TAG.to_owned())]))
        .expect(IN_SCHEMA);
    tags
}

/// A quest's tags, 0xD4: f0 `tags`, f1 [`DUNGEON_TAG`] for a large dungeon's quest (`dungeon`),
/// else none.
fn quest_tags(tags: &[&str], dungeon: bool) -> Body {
    let strings =
        |tags: &[&str]| Val::List(tags.iter().map(|tag| Val::Str((*tag).to_owned())).collect());
    let added: &[&str] = if dungeon { &[DUNGEON_TAG] } else { &[] };
    let mut body = Body::new(0xd4).expect(IN_SCHEMA);
    body.set(0, strings(tags))
        .and_then(|body| body.set(1, strings(added)))
        .expect(IN_SCHEMA);
    body
}

/// A kill quest's 0xC2 section 1 ([`KILL`]): its boss's id, eight bytes, 0 for one not born, its
/// adds' ids and whether they came (OBSERVED, the DW's spawns and engages).
fn kill_ids(born: Option<&libretrv_world::kill_quests::Born>) -> Vec<u8> {
    let boss = born.map_or(0, |born| born.boss.0);
    let adds = born.map_or(&[][..], |born| &born.adds[..]);
    let items = adds.iter().map(|add| Value::Fixed64(add.0)).collect();
    let section = Object {
        fields: vec![
            Field {
                number: 0,
                value: Value::Fixed64(boss),
            },
            Field {
                number: 1,
                value: Value::Vector {
                    items,
                    element: Element::Scalar(6),
                    header_extra: 0,
                },
            },
            Field {
                number: 2,
                value: Value::Varint(zigzag(i64::from(!adds.is_empty()))),
            },
        ],
    };
    let mut out = Vec::new();
    encode_object(&section, &mut out);
    out
}

/// An ended assault quest's trigger cell, 0xEE s0 f2: none (OBSERVED, the 3 ends of adventure
/// dungeons' skulls and the 4 spawns of ended ones).
const NO_TRIGGER: [i32; 3] = [i32::MAX; 3];

/// The chat notice of a quest's end, sent top level on the world connection to each player it
/// credits (`world_line`): OBSERVED DW (water/gap-1-2 §9.3), in the end's frame after its
/// portals and before its experience, its chest and `QuestRewardsGranted`. The
/// client shows it among its on-screen notices, not in the chat log (FACT: a world connection's
/// `#INFO` line goes to UI 0x36e's `ADD_MESSAGE`, `FUN_1404ec580`; seen so on the rig).
pub const QUEST_COMPLETE_LINE: &str = "$Quest_Complete";

/// The frame of the change of the quest `quest` of the totem `totem` to `stage`:
/// the wave in the quest's 0xEE s1 f1, the totem's rigid body ([`libretrv_world::skulls::armed_mask`])
/// and its sign, at the end `QuestRewardsGranted` (OBSERVED) and 0xC0 f12 first (OBSERVED, boom; a
/// wipe's ours, FACT that the client takes the Loot key again at -1). A swarm's goes in its own
/// form (0x2AC, `swarm_change`).
#[must_use]
pub fn quest_change(quest: u64, totem: u64, stage: &Stage, armed: Option<i64>) -> Vec<RawMessage> {
    let wave = match stage {
        Stage::Wave { index, .. } => i64::try_from(*index).ok(),
        Stage::Swarm {
            live,
            killed,
            running,
        } => return swarm_change((quest, totem), (live.len(), *killed, *running), armed),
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
    frame.push(totem_shown(totem, wave.is_some(), armed));
    frame
}

/// The totem's body passing hits while its quest runs (`running`), else meeting them at its
/// `armed` mask, and its sign on while it runs (0xCE f2).
fn totem_shown(totem: u64, running: bool, armed: Option<i64>) -> RawMessage {
    let mut shown = UpdateBuilder::new();
    if let Some(armed) = armed {
        let mut body = Delta::new(wires::RIGID_BODY).expect(IN_SCHEMA);
        let mask = if running { 0 } else { armed };
        body.set(11, Val::Int(mask)).expect(IN_SCHEMA);
        shown.push_delta(&body);
    }
    let mut sign = Delta::new(SIGN).expect(IN_SCHEMA);
    sign.set(2, Val::Bool(running)).expect(IN_SCHEMA);
    shown.push_delta(&sign);
    entity_update(totem, &[shown.bytes()])
}

/// A swarm quest's objective (`libretrv_world::kill_quests`): section 0 as the assault's (its
/// trigger's prefab, its cell, at its end none, FACT the visitor `FUN_1408306b0`); section 1 field
/// 0 its mob's prefab, 1 how many must die, 2 and 3 its counts no client function reads, 4 its
/// mobs alive (active while not empty), 5 its radius, 6 its circle, 7 out of range while it runs,
/// 10 to 12 its texts and 13 how many died, which the HUD shows as "Enemies killed: {f13} / {f1}"
/// (FACT `FUN_140825a00`, water/gap-1-2 §7). Its spawns are the official ones (OBSERVED DW, 33
/// swarm controllers); its changes INFERRED, as no swarm was fought.
const SWARM: u64 = 0x2ac;

/// What every official swarm quest showed (OBSERVED DW): before it, while it runs, away from it.
const SWARM_TEXTS: [(u64, &str); 3] = [
    (10, "$Quest_ActivateSkulls"),
    (11, "$Quest_AssaultDescription"),
    (12, "$Quest_OutOfRange"),
];

/// The swarm objective of `swarm` with its totem of the prefab `trigger` at the cell `at`, not
/// started, or ended (`ended`) with its count at its kills (module docs at [`SWARM`]; ours what is
/// left out: its empty lists, the client's own).
fn swarm_body(trigger: &str, at: [i32; 3], swarm: &Swarm, ended: bool) -> Body {
    let count = |count: u32| Val::Int(i64::from(count));
    let mut body = Body::new(SWARM).expect(IN_SCHEMA);
    let fields = [
        (0, 0, Val::Str(trigger.to_owned())),
        (0, 1, Val::Str(String::new())),
        (0, 2, Val::Ints(at.map(i64::from).to_vec())),
        (0, 4, Val::F64(-1.0)),
        (0, 5, Val::Floats(vec![0.0; 3])),
        (0, 6, Val::Int(0)),
        (0, 7, Val::F64(-1.0)),
        (1, 0, Val::Str(swarm.prefab())),
        (1, 1, count(swarm.kills)),
        (1, 2, count(swarm.live)),
        (1, 3, count(swarm.call)),
        (1, 5, Val::F32(RADIUS)),
        (1, 6, Val::Str(CIRCLE.to_owned())),
        (1, 7, Val::Bool(true)),
        (1, 8, Val::Str(String::new())),
        (1, 9, Val::Str(String::new())),
        (1, 13, count(if ended { swarm.kills } else { 0 })),
    ];
    let texts = SWARM_TEXTS.map(|(num, text)| (1, num, Val::Str(text.to_owned())));
    for (section, num, value) in fields.into_iter().chain(texts) {
        body.set_in(section, num, value).expect(IN_SCHEMA);
    }
    body
}

/// A swarm's mobs alive as its s1 f4 lists them, `live` entries (ours an empty one each: the
/// entry's class is UNKNOWN, and the client reads only whether the list is empty, FACT
/// `FUN_1403c8d20`).
fn swarm_live(live: usize) -> Val {
    Val::List(vec![Val::Obj(Obj::new()); live])
}

/// The frame of the change of the swarm quest `quest` of the totem `totem` (INFERRED, gems GQ3):
/// its `live` mobs alive in s1 f4, f7 false while it runs (`running`), and `killed` in f13; then
/// the totem's body and sign, as an assault's ([`quest_change`]).
fn swarm_change(
    (quest, totem): (u64, u64),
    (live, killed, running): (usize, usize, bool),
    armed: Option<i64>,
) -> Vec<RawMessage> {
    let mut swarm = Delta::new(SWARM).expect(IN_SCHEMA);
    let killed = Val::Int(i64::try_from(killed).unwrap_or(i64::MAX));
    let fields = [
        (4, swarm_live(live)),
        (7, Val::Bool(!running)),
        (13, killed),
    ];
    for (num, value) in fields {
        swarm.set_in(1, num, value).expect(IN_SCHEMA);
    }
    let mut run = UpdateBuilder::new();
    run.push_delta(&swarm);
    vec![
        entity_update(quest, &[run.bytes()]),
        totem_shown(totem, running, armed),
    ]
}

/// What `stage` sets of the quest's statuses (OBSERVED, boom; the official f3 came 0.2 to 1.2 s
/// after the start): at a wave, s1 f3 false and its entry of f11 replaced by its mobs'; at deaths,
/// theirs set in place. An entry is an object holding the vector at field 0, and the map's count
/// its size, the wave's index and one (the client uses no count of a map, FACT).
fn statuses(assault: &mut Delta, stage: &Stage) {
    let entry = |vector| Val::Obj(Obj::new().with(0, vector));
    let status = |&(mob, died): &(libretrv_world::EntityId, bool)| {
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
        Stage::Waiting | Stage::Ended { .. } | Stage::Swarm { .. } => return,
    };
    assault.map_count(11, key + 1).expect(IN_SCHEMA);
}

/// The spawn quest of a Dark Heart (`libretrv_world::dark_hearts`): its component, section 0 its
/// trigger's prefab, a name and the trigger's cell, f4 the world time of its start (−1 before;
/// OBSERVED at both starts); section 1 its prisms' prefab, f1 75 (UNKNOWN), its time in seconds,
/// every prism cell and its turn, and the texts it shows while it runs and before (FACT names,
/// quests.binfab; OBSERVED on all 27 sightings).
const SPAWN_QUEST: u64 = 0x1ee;

/// The spawn quest's s1 f1 (OBSERVED 75 on all 27; UNKNOWN, not the count it needs: both runs ended
/// alike at 61 of 101 and 49 of 84 broken).
const SPAWN_F1: i64 = 75;

/// The spawn quest's texts: while it runs ("Collect Radiant Shards") and before ("Dark Heart").
const HEART_TEXTS: [(u64, &str); 2] = [
    (5, "$Quest_RadiantPrisms_Active"),
    (6, "$Quest_RadiantPrisms_Inactive"),
];

/// A Dark Heart's region's shape, 0xC0 f9 f2: 4, a box from the cell f0 to f1 (OBSERVED, 27 of 27;
/// FACT, shapes 4 to 6 are the box between f0 and f1).
const HEART_SHAPE: i64 = 4;

/// The marker the quest names, 0xC0 f15 and f16, and its 0x180 f0 once it ended (OBSERVED, 27 of
/// 27 and 2 of 2): the red X stamped over its lair at its end.
const HEART_MARKER: &str = "poi/red_x";

/// The completion prefabs' kind in 0x17E f1 (OBSERVED 2 for each of the refuge's 4 portals).
const PORTAL_KIND: i64 = 2;

/// The components of a Dark Heart's quest past 0xC0 and 0x1EE: its end's marker (0x180), its
/// trigger's cell (0x266), a list the end sets (0x1A8) and its completion portals (0x17E), each a
/// flag at its end (OBSERVED; what they do UNKNOWN).
const MARKER: u64 = 0x180;
const TRIGGER_CELL: u64 = 0x266;
const ENDED_LIST: u64 = 0x1a8;
const PORTALS: u64 = 0x17e;

/// The tags of a Dark Heart's quest, 0xD4 f0 (INFERRED by their lengths, 10 and 9, OBSERVED masked
/// on all 27; ours the names).
const HEART_TAGS: [&str; 2] = ["spawnquest", "darkheart"];

/// `WORLD_SPAWN_ENTITY {0: quest, 1: entity, 3/4/5: cell}`: the quest of a Dark Heart, of the
/// prefab `trigger`, its prisms of the prefab `prism` standing `last` seconds, not started, in the
/// official order of its components (OBSERVED, 27 sightings): the transform at the trigger's cell,
/// 0xC0 (its region the lair's box, its marker), 0x1EE, 0x0C, 0xD4, 0x180, 0x266, 0x1A8 and, for a
/// lair with completion spots, 0x17E. Ours what is left out: 0xC0 f10, f14 and f21, and 0x1EE s0
/// f1's masked name.
#[must_use]
pub fn heart_spawn(
    quest: &libretrv_world::dark_hearts::HeartQuest,
    trigger: &str,
    prism: &str,
    last: f64,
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
    let cell = |cell: [i32; 3]| Val::Ints(cell.map(i64::from).to_vec());
    let position = quest.at.map(|v| v as f32);
    let (low, high) = quest.region;
    let region = Obj::new().with(0, cell(low)).with(1, cell(high));
    let region = region.with(2, Val::Int(HEART_SHAPE));
    let region = region.with(3, Val::Floats(position.to_vec()));
    let mut controller = Body::new(CONTROLLER).expect(IN_SCHEMA);
    controller
        .set(9, Val::Obj(region))
        .and_then(|c| c.set(15, Val::Str(HEART_MARKER.to_owned())))
        .and_then(|c| c.set(16, Val::Str(HEART_MARKER.to_owned())))
        .expect(IN_SCHEMA);
    let mut spawn = Body::new(SPAWN_QUEST).expect(IN_SCHEMA);
    let cells = quest.prisms.iter().map(|&(at, _)| cell(at)).collect();
    let turns = quest
        .prisms
        .iter()
        .map(|&(_, turns)| Val::Int(turns.into()));
    let fields = [
        (0, 0, Val::Str(trigger.to_owned())),
        (0, 1, Val::Str(String::new())),
        (0, 2, cell(quest.at)),
        (1, 0, Val::List(vec![Val::Str(prism.to_owned())])),
        (1, 1, Val::Int(SPAWN_F1)),
        (1, 2, Val::F64(last)),
        (1, 3, Val::List(cells)),
        (1, 4, Val::List(turns.collect())),
    ];
    let texts = HEART_TEXTS.map(|(num, text)| (1, num, Val::Str(text.to_owned())));
    for (section, num, value) in fields.into_iter().chain(texts) {
        spawn.set_in(section, num, value).expect(IN_SCHEMA);
    }
    let mut tags = Body::new(0xd4).expect(IN_SCHEMA);
    let named = HEART_TAGS.map(|tag| Val::Str(tag.to_owned())).to_vec();
    tags.set(0, Val::List(named)).expect(IN_SCHEMA);
    let mut marker = Body::new(MARKER).expect(IN_SCHEMA);
    marker.set(0, Val::Str(String::new())).expect(IN_SCHEMA);
    let mut trigger_cell = Body::new(TRIGGER_CELL).expect(IN_SCHEMA);
    trigger_cell.set(0, cell(quest.at)).expect(IN_SCHEMA);
    let mut entity = EntityBuilder::new(QUEST_KIND_BYTE, quest.quest.0.cast_signed());
    entity
        .push_raw(0x00, own)
        .push(&transform(position, None, None))
        .push(&controller)
        .push(&spawn)
        .push_default(0x0c)
        .expect(IN_SCHEMA)
        .push(&tags)
        .push(&marker)
        .push(&trigger_cell)
        .push_default(ENDED_LIST)
        .expect(IN_SCHEMA);
    if !quest.portals.is_empty() {
        let mut portals = Body::new(PORTALS).expect(IN_SCHEMA);
        let n = quest.portals.len();
        portals
            .set(
                0,
                Val::List(quest.portals.iter().map(|&at| cell(at)).collect()),
            )
            .and_then(|p| p.set(1, Val::List(vec![Val::Int(PORTAL_KIND); n])))
            .and_then(|p| p.set(2, Val::List(vec![Val::F32(0.0); n])))
            .expect(IN_SCHEMA);
        entity.push(&portals);
    }
    let mut fields = vec![
        RawField::new(0, RawValue::Varint(quest.quest.0)),
        RawField::bytes(1, entity.assemble()),
    ];
    fields.extend(cell_fields(3, position));
    RawMessage {
        type_id: wire::WorldSpawnEntity::TYPE_ID,
        fields,
    }
}

/// The frame of a Dark Heart's quest's change (OBSERVED, both runs): at its start its 0x1EE s0 f4,
/// the world time of the start in the recipient's clock `started`, and its trigger's body passing
/// hits (`armed`: its prefab has a rigid body) and its sign on (OBSERVED at the start by a hit; ours
/// at the Loot key's); at its end `QuestRewardsGranted` where `granted` says, then 0xC0 f12, the
/// marker named and set in 0x180, 0x1A8 f1 and, with `portals`, 0x17E f3. A player who comes after
/// the end (`granted` none) is shown the trigger as the start left it too, as those present saw it
/// (ours: no capture holds a late join).
#[must_use]
pub fn heart_change(
    quest: u64,
    trigger: u64,
    (started, armed): (Option<f64>, bool),
    ended: Option<(Option<[f32; 3]>, bool)>,
) -> Vec<RawMessage> {
    let mut frame = Vec::new();
    let mut run = UpdateBuilder::new();
    if let Some((granted, portals)) = ended {
        let event = net_event::QUEST_REWARDS_GRANTED;
        let component = net_event::QUEST_CONTROLLER_COMPONENT;
        let rewards = granted.map(|at| action_event(quest, event, &[Param::Vec3f(at)], component));
        frame.extend(rewards);
        let mut controller = Delta::new(CONTROLLER).expect(IN_SCHEMA);
        controller.set(12, Val::Bool(true)).expect(IN_SCHEMA);
        let mut marker = Delta::new(MARKER).expect(IN_SCHEMA);
        marker
            .set(0, Val::Str(HEART_MARKER.to_owned()))
            .and_then(|m| m.set(1, Val::Bool(true)))
            .expect(IN_SCHEMA);
        let mut list = Delta::new(ENDED_LIST).expect(IN_SCHEMA);
        list.set(1, Val::Bool(true)).expect(IN_SCHEMA);
        run.push_delta(&controller)
            .push_delta(&marker)
            .push_delta(&list);
        if portals {
            let mut portals = Delta::new(PORTALS).expect(IN_SCHEMA);
            portals.set(3, Val::Bool(true)).expect(IN_SCHEMA);
            run.push_delta(&portals);
        }
        frame.push(entity_update(quest, &[run.bytes()]));
        if granted.is_none() {
            frame.push(heart_armed(trigger, armed));
        }
        return frame;
    }
    let Some(started) = started else {
        return frame;
    };
    let mut spawn = Delta::new(SPAWN_QUEST).expect(IN_SCHEMA);
    spawn.set_in(0, 4, Val::F64(started)).expect(IN_SCHEMA);
    run.push_delta(&spawn);
    frame.push(entity_update(quest, &[run.bytes()]));
    frame.push(heart_armed(trigger, armed));
    frame
}

/// A started Dark Heart's trigger: its body passing hits (0x0A f11 0) when `armed`, and its sign
/// on (0xCE f2).
fn heart_armed(trigger: u64, armed: bool) -> RawMessage {
    let mut shown = UpdateBuilder::new();
    if armed {
        let mut body = Delta::new(wires::RIGID_BODY).expect(IN_SCHEMA);
        body.set(11, Val::Int(0)).expect(IN_SCHEMA);
        shown.push_delta(&body);
    }
    let mut sign = Delta::new(SIGN).expect(IN_SCHEMA);
    sign.set(2, Val::Bool(true)).expect(IN_SCHEMA);
    shown.push_delta(&sign);
    entity_update(trigger, &[shown.bytes()])
}

/// The update after a prism's birth in its frame: 0x142 f0, the seconds after which it removes
/// itself, the Dark Heart's time (OBSERVED 45.0, 185 of 185; FACT the field).
#[must_use]
pub fn prism_lifetime(prism: u64, last: f64) -> RawMessage {
    let mut life = Body::new(0x142).expect(IN_SCHEMA);
    life.set(0, Val::F64(last)).expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push(&life);
    entity_update(prism, &[run.bytes()])
}

/// A dungeon boss's quest's objective (`libretrv_world::kill_quests`): section 0 field 0 its
/// boss's prefab, 1 its name key, which the HUD's `$Quest_KillDescription` names, 2 its minions'
/// prefabs, 3 its boss born, 4 its boss dead (FACT: the visitor `FUN_140827620`, the description
/// `FUN_1408274e0`, f3 and f4 read by `FUN_1408275b0` and `FUN_1408275c0`). Its section 1, which
/// the client's schema lacks and no path of it reads (FACT, the visitor), holds its boss's id
/// (f0, eight bytes), its minions' (f1) and whether they came (f2), as the official spawns send
/// them (OBSERVED, every DW kill quest, water/gap-1-2 §5).
const KILL: u64 = 0xc2;

/// The quest's tags, 0xD4 f0 by its type (a kill's [`KILL_TAGS`], an assault's [`TAG`]) and f1
/// [`DUNGEON_TAG`] for a large dungeon's quests, none for a lair's (OBSERVED, every DW quest,
/// water/gap-1-2 §3).
const KILL_TAGS: [&str; 2] = ["affixes", "killquest"];
const DUNGEON_TAG: &str = "dungeon";

/// The tiny quest offer a quest's end would spawn, 0xC0 f23 `[{0: [1, 100], 1: offer}]`, by its
/// role (OBSERVED, every DW quest: a lair's and a room's `offer_standard`, a large dungeon's
/// boss's `offer_3star`, water/gap-1-2 §3). The offer is not spawned: the owner dropped Tiny
/// Quests (2026-12-11).
const OFFER_SMALL: &str = "gameplay/tinyquest/offer_standard";
const OFFER_LARGE: &str = "gameplay/tinyquest/offer_3star";

/// A lesser boss's region's shape, a box from the cell f9 f0 to f9 f1 (OBSERVED 55 of 55; FACT,
/// shapes 4 to 6 are the box between them), and a large dungeon's boss's (OBSERVED 45 of 45).
const LESSER_SHAPE: i64 = 4;
const BOSS_SHAPE: i64 = 5;

/// What each role's quest carries (OBSERVED, all 363 kill quest spawns of aw and na): 0xC0 f10,
/// its region's shape and f9 f4 (UNKNOWN).
fn kill_form(role: QuestRole) -> (i64, i64, &'static [i64]) {
    match role {
        QuestRole::Lair => (6, REGION_SHAPE, &[2, 4]),
        QuestRole::Lesser => (2, LESSER_SHAPE, &[2, 4]),
        QuestRole::Boss => (10, BOSS_SHAPE, &[5]),
    }
}

/// The marker a quest's 0x180 f0 names (OBSERVED): a lair's none until its end, then the red X
/// (4 of 4 ends); a large dungeon's boss's `poi/red_x_dungeon` (45 of 45 spawns; ours, kept at its
/// end, which no capture holds); a lesser boss's quest holds no 0x180, 0x266 or 0x17E (55 of 55).
fn kill_marker(role: QuestRole, ended: bool) -> Option<&'static str> {
    match role {
        QuestRole::Lair if ended => Some(HEART_MARKER),
        QuestRole::Lair => Some(""),
        QuestRole::Lesser => None,
        QuestRole::Boss => Some("poi/red_x_dungeon"),
    }
}

/// The quest portals' kinds in 0x17E f1: 1 the completion spot's, beside the boss, 2 the exit's
/// (OBSERVED [1, 2] on the lairs' and bosses' quests, the first beside the quest's cell; INFERRED
/// which spot is which).
fn portal_kind(spot: Spot) -> i64 {
    match spot {
        Spot::Completion => 1,
        _ => 2,
    }
}

/// `WORLD_SPAWN_ENTITY {0: quest, 1: entity, 3/4/5: cell}`: a dungeon boss's quest as it stands, its
/// end's chest `chest` (0xC0 f14), in the official order of its components (OBSERVED, all 363 kill
/// quest spawns): its own 0x00, the transform at its cell, 0xC0, 0xC2, 0x0C, its tags (0xD4,
/// `KILL_TAGS`) and, but for a lesser boss's, 0x180 (its marker named once it ended), 0x266 (the
/// dungeon's map record, OBSERVED), then 0x1A8 (a lair's switched traps in f0) and, with quest
/// portals, 0x17E. An ended quest is spawned ended, as the official server's spawn after an end
/// (OBSERVED). 0xC0 f21 is its name, where it has one (OBSERVED, every official quest;
/// [`libretrv_world::world_quests`]), f9 f5 its uuid and f23 its offer (OBSERVED, every DW
/// quest).
///
/// A spot's Cursed Skulls' quest, of the totem prefab `trigger`, holds the assault (0xEE) in place
/// of 0xC2 and its tag (0xD4) after 0x0C (OBSERVED, all 122 skull quest spawns), ended with no
/// trigger cell (`i32::MAX` three times, OBSERVED 4 of 4); a swarm's the swarm (0x2AC, `SWARM`)
/// and its tag `swarmer` (OBSERVED DW, 33 swarm controllers), ended so too.
#[must_use]
pub fn kill_spawn(quest: &KillQuest, chest: &str, trigger: &str) -> RawMessage {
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
    let (kind, shape, f4) = kill_form(quest.role);
    let marker = kill_marker(quest.role, quest.ended);
    let cell = |cell: [i32; 3]| Val::Ints(cell.map(i64::from).to_vec());
    let position = quest.at.map(|v| v as f32);
    let (low, high) = quest.region;
    let region = Obj::new().with(0, cell(low)).with(1, cell(high));
    let region = region.with(2, Val::Int(shape));
    let region = region.with(3, Val::Floats(position.to_vec()));
    let region = region.with(4, Val::List(f4.iter().map(|&v| Val::Int(v)).collect()));
    let region = region.with(5, Val::Str(quest.uuid()));
    let range = Val::Ints(vec![0, 100]);
    let chest = Obj::new()
        .with(0, range)
        .with(1, Val::Str(chest.to_owned()));
    let chest = Val::Obj(chest.with(2, Val::F32(1.0)));
    let large = quest.role == QuestRole::Boss;
    let offer_prefab = if large { OFFER_LARGE } else { OFFER_SMALL };
    let offer = Obj::new().with(0, Val::Ints(vec![1, 100]));
    let offer = Val::Obj(offer.with(1, Val::Str(offer_prefab.to_owned())));
    let mut controller = Body::new(CONTROLLER).expect(IN_SCHEMA);
    let fields = [
        (9, Val::Obj(region)),
        (10, Val::Int(kind)),
        (12, Val::Bool(quest.ended)),
        (14, Val::List(vec![chest])),
        (15, Val::Str(HEART_MARKER.to_owned())),
        (16, Val::Str(HEART_MARKER.to_owned())),
        (23, Val::List(vec![offer])),
    ];
    let name = quest.name.iter().map(|name| (21, Val::Str(name.clone())));
    for (num, value) in fields.into_iter().chain(name) {
        controller.set(num, value).expect(IN_SCHEMA);
    }
    let objective = match &quest.objective {
        Objective::Kill {
            boss,
            name,
            adds,
            born,
        } => {
            let mut kill = Body::new(KILL).expect(IN_SCHEMA);
            let adds = adds.iter().map(|add| Val::Str(add.clone()));
            let fields = [
                (0, Val::Str(boss.clone())),
                (1, Val::Str(name.clone())),
                (2, Val::List(adds.collect())),
                (3, Val::Bool(born.is_some())),
                (4, Val::Bool(quest.ended)),
            ];
            for (num, value) in fields {
                kill.set(num, value).expect(IN_SCHEMA);
            }
            let mut body = kill.encode();
            body.extend(kill_ids(born.as_ref()));
            Some(body)
        }
        Objective::Skulls(_) | Objective::Swarm(_) | Objective::Invasion(_) => None,
    };
    let assaulted = match &quest.objective {
        Objective::Kill { .. } => None,
        Objective::Skulls(waves) => {
            let at = if quest.ended { NO_TRIGGER } else { quest.at };
            Some(assault(trigger, at, waves, None))
        }
        Objective::Swarm(swarm) => {
            let at = if quest.ended { NO_TRIGGER } else { quest.at };
            Some(swarm_body(trigger, at, swarm, quest.ended))
        }
        Objective::Invasion(invasion) => {
            let at = if quest.ended { NO_TRIGGER } else { quest.at };
            Some(invasion_body(trigger, at, invasion, quest.ended))
        }
    };
    let mut entity = EntityBuilder::new(QUEST_KIND_BYTE, quest.quest.0.cast_signed());
    entity
        .push_raw(0x00, own)
        .push(&transform(position, None, None))
        .push(&controller);
    if let Some(kill) = objective {
        entity.push_raw(KILL, kill);
    }
    if let Some(assaulted) = &assaulted {
        entity.push(assaulted);
    }
    entity.push_default(0x0c).expect(IN_SCHEMA);
    let tags = match quest.objective {
        Objective::Kill { .. } => Some(&KILL_TAGS[..]),
        Objective::Skulls(_) => Some(&[TAG][..]),
        Objective::Swarm(_) => Some(&[SWARM_TAG][..]),
        Objective::Invasion(_) => None,
    };
    if let Some(tags) = tags {
        entity.push(&quest_tags(tags, quest.role != QuestRole::Lair));
    }
    if let Some(marker) = marker {
        let mut shown = Body::new(MARKER).expect(IN_SCHEMA);
        shown
            .set(0, Val::Str(marker.to_owned()))
            .and_then(|m| m.set(1, Val::Bool(quest.ended)))
            .expect(IN_SCHEMA);
        let mut trigger_cell = Body::new(TRIGGER_CELL).expect(IN_SCHEMA);
        trigger_cell.set(0, cell(quest.record)).expect(IN_SCHEMA);
        entity.push(&shown).push(&trigger_cell);
    }
    let mut list = Body::new(ENDED_LIST).expect(IN_SCHEMA);
    let traps = quest.traps.iter().map(|&at| cell(at)).collect();
    list.set(0, Val::List(traps))
        .and_then(|list| list.set(1, Val::Bool(quest.ended)))
        .expect(IN_SCHEMA);
    entity.push(&list);
    if marker.is_some() && !quest.portals.is_empty() {
        let n = quest.portals.len();
        let cells = quest.portals.iter().map(|&(_, at)| cell(at)).collect();
        let kinds = quest
            .portals
            .iter()
            .map(|&(spot, _)| Val::Int(portal_kind(spot)));
        let mut portals = Body::new(PORTALS).expect(IN_SCHEMA);
        portals
            .set(0, Val::List(cells))
            .and_then(|p| p.set(1, Val::List(kinds.collect())))
            .and_then(|p| p.set(2, Val::List(vec![Val::F32(0.0); n])))
            .and_then(|p| p.set(3, Val::Bool(quest.ended)))
            .expect(IN_SCHEMA);
        entity.push(&portals);
    }
    let mut fields = vec![
        RawField::new(0, RawValue::Varint(quest.quest.0)),
        RawField::bytes(1, entity.assemble()),
    ];
    fields.extend(cell_fields(3, position));
    RawMessage {
        type_id: wire::WorldSpawnEntity::TYPE_ID,
        fields,
    }
}

/// The frame of a dungeon boss's quest's end (OBSERVED, the na capture's 4 ends, after the chest's
/// spawn): `QuestRewardsGranted` at `granted`, then 0xC0 f12, 0xC2 f4 (in the frame before it at
/// a lair's end, OBSERVED; in the same here, ours), and, but for a lesser boss's, its marker named
/// and set in 0x180, then 0x1A8 f1 and, with quest portals, 0x17E f3. A Cursed Skulls' quest's
/// holds 0xEE's end in place of 0xC2's: no trigger cell and no wave (OBSERVED, the 3 ends seen);
/// a swarm's 0x2AC's: no trigger cell, no mob alive and its count at its kills, which the client
/// takes for its end (FACT `FUN_140825d60`; INFERRED the frame, as the assault's); the Shadow
/// Colosseum's 0x2DC's: no trigger cell and s1 f13 (OBSERVED c1101b conn 8, its end).
#[must_use]
pub fn kill_end(quest: &KillQuest, granted: [f32; 3]) -> Vec<RawMessage> {
    let id = quest.quest.0;
    let event = net_event::QUEST_REWARDS_GRANTED;
    let component = net_event::QUEST_CONTROLLER_COMPONENT;
    let rewards = action_event(id, event, &[Param::Vec3f(granted)], component);
    let marker = kill_marker(quest.role, true);
    let mut run = UpdateBuilder::new();
    let mut controller = Delta::new(CONTROLLER).expect(IN_SCHEMA);
    controller.set(12, Val::Bool(true)).expect(IN_SCHEMA);
    let objective = match &quest.objective {
        Objective::Kill { .. } => {
            let mut kill = Delta::new(KILL).expect(IN_SCHEMA);
            kill.set(4, Val::Bool(true)).expect(IN_SCHEMA);
            kill
        }
        Objective::Skulls(_) => {
            let mut assault = Delta::new(ASSAULT).expect(IN_SCHEMA);
            let none = Val::Ints(NO_TRIGGER.map(i64::from).to_vec());
            assault.set_in(0, 2, none).expect(IN_SCHEMA);
            assault.set_in(1, 1, Val::Int(-1)).expect(IN_SCHEMA);
            assault
        }
        Objective::Swarm(swarm) => {
            let mut ended = Delta::new(SWARM).expect(IN_SCHEMA);
            let none = Val::Ints(NO_TRIGGER.map(i64::from).to_vec());
            ended.set_in(0, 2, none).expect(IN_SCHEMA);
            ended.set_in(1, 4, swarm_live(0)).expect(IN_SCHEMA);
            let killed = Val::Int(i64::from(swarm.kills));
            ended.set_in(1, 13, killed).expect(IN_SCHEMA);
            ended
        }
        Objective::Invasion(_) => {
            let mut invasion = Delta::new(INVASION).expect(IN_SCHEMA);
            let none = Val::Ints(NO_TRIGGER.map(i64::from).to_vec());
            invasion.set_in(0, 2, none).expect(IN_SCHEMA);
            invasion.set_in(1, 13, Val::Bool(true)).expect(IN_SCHEMA);
            invasion
        }
    };
    run.push_delta(&controller).push_delta(&objective);
    if let Some(marker) = marker {
        let mut shown = Delta::new(MARKER).expect(IN_SCHEMA);
        shown
            .set(0, Val::Str(marker.to_owned()))
            .and_then(|m| m.set(1, Val::Bool(true)))
            .expect(IN_SCHEMA);
        run.push_delta(&shown);
    }
    let mut list = Delta::new(ENDED_LIST).expect(IN_SCHEMA);
    list.set(1, Val::Bool(true)).expect(IN_SCHEMA);
    run.push_delta(&list);
    if marker.is_some() && !quest.portals.is_empty() {
        let mut portals = Delta::new(PORTALS).expect(IN_SCHEMA);
        portals.set(3, Val::Bool(true)).expect(IN_SCHEMA);
        run.push_delta(&portals);
    }
    vec![rewards, entity_update(id, &[run.bytes()])]
}

/// The world quest service's component, `worldquestservice`'s 0xC6 (FACT: f5 a bigmap of
/// `MasterQuestInfo`, f6 a bigmap of `QuestCompleteInfo {0: coordinate, 1: the quest's region
/// shape, 2: int}` by quest entity id).
pub const WORLD_QUESTS: u64 = 0xc6;

/// A quest's region shape as 0xC6 f6 f1 names it ([`world_quests_done`]): its quest's 0xC0 f9
/// f2 (OBSERVED: 4 and 5 beside the lesser and large dungeons' bosses' quests, 2 the rest, aw 30
/// and na 11 inserts; FACT the enum, `None`, `SmallCylinder`, `MediumCylinder`, `LargeCylinder`,
/// `DungeonRoom`, `DungeonBoss`, `DungeonMaster`).
#[must_use]
pub fn kill_shape(role: QuestRole) -> i64 {
    kill_form(role).1
}

/// A Cursed Skulls quest's region shape (0xC6 f6 f1), its 0xC0 f9 f2's.
pub const ASSAULT_SHAPE: i64 = REGION_SHAPE;

/// A Dark Heart's quest's region shape (0xC6 f6 f1), its 0xC0 f9 f2's.
pub const HEART_QUEST_SHAPE: i64 = HEART_SHAPE;

/// The update of the world quest service `service` inserting each of `done`, `(quest, cell,
/// shape)`, into 0xC6 f6, of `count` entries after them (OBSERVED, aw 30 and na 11 inserts at the
/// quests' ends, one each: `ee06`, the element tag of the count, op 1, the quest's id, `{0: its
/// cell, 1: its shape}`; f2 left out as the inserts leave it).
#[must_use]
pub fn world_quests_done(service: u64, count: usize, done: &[(u64, [i32; 3], i64)]) -> RawMessage {
    use libretrv_content::binfab::Element;
    use libretrv_content::varint::write_uleb;
    let mut body = Vec::new();
    write_uleb(Element::Composite(6).token(6), &mut body);
    write_uleb(Element::Composite(2).token(count as u64), &mut body);
    for &(quest, cell, shape) in done {
        body.push(1);
        write_uleb(zigzag(quest.cast_signed()), &mut body);
        write_uleb(Element::Scalar(0xc).token(0), &mut body);
        write_uleb(Element::Scalar(0).token(3), &mut body);
        for value in cell {
            write_uleb(zigzag(i64::from(value)), &mut body);
        }
        write_uleb(Element::Scalar(0).token(1), &mut body);
        write_uleb(zigzag(shape), &mut body);
        body.push(0x1e);
    }
    body.extend_from_slice(&[0x04, 0x00, 0x1e]);
    let mut component = Vec::new();
    write_uleb(WORLD_QUESTS, &mut component);
    write_uleb(body.len() as u64, &mut component);
    component.extend_from_slice(&body);
    entity_update(service, &[component])
}

/// The Shadow Colosseum's invasion quest (`libretrv_world::invasions`), in place of the assault
/// form (OBSERVED c1101b conn 8, its spawn and every change of its run): section 0 field 0 its
/// trigger's prefab, 2 its cell, 4 the world time of its start, below 0 before it and after a
/// wipe, 6 its trigger's mask at the start; section 1 field 0 the invaders besides its golem, 1
/// how long it lasts in seconds, 10 the invaders alive by entity id, `{0: prefab}` (each added
/// fresh, op 1, and removed, op 3, as they come and go), 11 false once
/// its fight is on, 12 the world time of its last call and 17 of its last golem call, 13 true at
/// its end, 14 its golem, 15 how many golems must die and 16 how many did, 7 to 9 and 19 its texts.
/// The client counts a quest of this form as running from s0 f4 at or above 0 until s1 f13, and at
/// each turn hides its trigger, found through the kind-5 cell at s0 f2, or shows it again (FACT,
/// `FUN_1403c66d0` and `FUN_1403c6d50`); the HUD's lines are "Survive {time}" from f1 and f4, and
/// the golems' count of f15 under the name f19 (FACT, the line's format; OBSERVED on the client).
const INVASION: u64 = 0x2dc;

/// What the official Colosseum's quest carried in section 1 (OBSERVED c1101b conn 8, its spawn;
/// UNKNOWN what the client reads them for): f2, f3 (the official invaders came 8 to 47 blocks from
/// its skull) and f18.
const INVASION_FLOATS: [(u64, f32); 3] = [(2, 6.5), (3, 40.0), (18, 10.0)];

/// The Colosseum's quest's texts (OBSERVED c1101b conn 8; FACT names, the language table): before
/// it ("Activate the Cursed Skulls"), while it runs, away from it, and its golems' name.
const INVASION_TEXTS: [(u64, &str); 4] = [
    (7, "$Quest_ActivateSkulls"),
    (8, "$Quest_Invasion_Active"),
    (9, "$Quest_OutOfRange"),
    (19, "$quest_invasion_shadow_targetname"),
];

/// The Colosseum's quest's world times before any (its s1 f12 and f17's default, OBSERVED at its
/// spawn).
const NEVER: f64 = f64::MIN;

/// The Colosseum's quest's own component, whole (module docs at [`INVASION`]): of the trigger
/// `trigger` at the cell `at`, not started, ended when `ended`.
fn invasion_body(trigger: &str, at: [i32; 3], quest: &InvasionQuest, ended: bool) -> Body {
    let invader = |prefab: &String| Val::Obj(Obj::new().with(0, Val::Str(prefab.clone())));
    let mut body = Body::new(INVASION).expect(IN_SCHEMA);
    let fields = [
        (0, 0, Val::Str(trigger.to_owned())),
        (0, 1, Val::Str(String::new())),
        (0, 2, Val::Ints(at.map(i64::from).to_vec())),
        (0, 4, Val::F64(-1.0)),
        (0, 5, Val::Floats(vec![0.0; 3])),
        (0, 6, Val::Int(0)),
        (0, 7, Val::F64(-1.0)),
        (1, 0, Val::List(quest.others.iter().map(invader).collect())),
        (1, 1, Val::F64(quest.survive_s as f64)),
        (1, 10, Val::Map(Vec::new())),
        (1, 11, Val::Bool(true)),
        (1, 12, Val::F64(NEVER)),
        (1, 13, Val::Bool(ended)),
        (1, 14, invader(&quest.golem)),
        (
            1,
            15,
            Val::Int(i64::try_from(quest.golems).unwrap_or(i64::MAX)),
        ),
        (1, 16, Val::Int(0)),
        (1, 17, Val::F64(NEVER)),
    ];
    let floats = INVASION_FLOATS.map(|(num, value)| (1, num, Val::F32(value)));
    let texts = INVASION_TEXTS.map(|(num, text)| (1, num, Val::Str(text.to_owned())));
    for (section, num, value) in fields.into_iter().chain(floats).chain(texts) {
        body.set_in(section, num, value).expect(IN_SCHEMA);
    }
    body
}

/// The frame of the change `change` of the Colosseum's quest `quest` of the skull `totem` (module
/// docs at `INVASION`; the forms OBSERVED c1101b conn 8, a wipe's ours from the fields'
/// defaults), `time` the world time of an instant. At its start, a wipe and for a player who comes
/// while it runs, the skull's body and sign as the client sets them itself ([`quest_change`]'s,
/// the skull's `armed` mask).
#[must_use]
pub fn invasion_change(
    (quest, totem): (u64, u64),
    change: &InvasionChange,
    time: impl Fn(Instant) -> f64,
    armed: Option<i64>,
) -> Vec<RawMessage> {
    let mut invasion = Delta::new(INVASION).expect(IN_SCHEMA);
    let entry = |prefab: &str| Val::Obj(Obj::new().with(0, Val::Str(prefab.to_owned())));
    let count = |golems: usize| Val::Int(i64::try_from(golems).unwrap_or(i64::MAX));
    let mask = Val::Int(armed.unwrap_or(0));
    let running = match change {
        InvasionChange::Started { at } => {
            invasion.set_in(0, 4, Val::F64(time(*at))).expect(IN_SCHEMA);
            invasion.set_in(0, 6, mask).expect(IN_SCHEMA);
            invasion.set_in(1, 11, Val::Bool(false)).expect(IN_SCHEMA);
            Some(true)
        }
        InvasionChange::Called { at, golem } => {
            let at = Val::F64(time(*at));
            if *golem {
                invasion.set_in(1, 17, at.clone()).expect(IN_SCHEMA);
            }
            invasion.set_in(1, 12, at).expect(IN_SCHEMA);
            None
        }
        InvasionChange::Born { invader, prefab } => {
            let entry = entry(prefab);
            invasion
                .insert_entry(10, invader.0, entry)
                .expect(IN_SCHEMA);
            None
        }
        InvasionChange::Gone { invaders, golems } => {
            for invader in invaders {
                invasion.remove_entry(10, invader.0).expect(IN_SCHEMA);
            }
            if let Some(golems) = golems {
                invasion.set_in(1, 16, count(*golems)).expect(IN_SCHEMA);
            }
            None
        }
        InvasionChange::Waiting => {
            let fields = [
                (0, 4, Val::F64(-1.0)),
                (1, 10, Val::Map(Vec::new())),
                (1, 11, Val::Bool(true)),
                (1, 12, Val::F64(NEVER)),
                (1, 16, Val::Int(0)),
                (1, 17, Val::F64(NEVER)),
            ];
            for (section, num, value) in fields {
                invasion.set_in(section, num, value).expect(IN_SCHEMA);
            }
            Some(false)
        }
        InvasionChange::Running(state) => {
            let at = |at: Option<Instant>| Val::F64(at.map_or(NEVER, &time));
            let fields = [
                (0, 4, Val::F64(time(state.started))),
                (0, 6, mask),
                (1, 11, Val::Bool(false)),
                (1, 12, at(state.called)),
                (1, 16, count(state.golems)),
                (1, 17, at(state.golem_called)),
            ];
            for (section, num, value) in fields {
                invasion.set_in(section, num, value).expect(IN_SCHEMA);
            }
            for (invader, prefab) in &state.invaders {
                invasion
                    .insert_entry(10, invader.0, entry(prefab))
                    .expect(IN_SCHEMA);
            }
            Some(true)
        }
    };
    let mut run = UpdateBuilder::new();
    run.push_delta(&invasion);
    let mut frame = vec![entity_update(quest, &[run.bytes()])];
    if let Some(running) = running {
        let mut shown = UpdateBuilder::new();
        if let Some(armed) = armed {
            let mut body = Delta::new(wires::RIGID_BODY).expect(IN_SCHEMA);
            let mask = if running { 0 } else { armed };
            body.set(11, Val::Int(mask)).expect(IN_SCHEMA);
            shown.push_delta(&body);
        }
        let mut sign = Delta::new(SIGN).expect(IN_SCHEMA);
        sign.set(2, Val::Bool(running)).expect(IN_SCHEMA);
        shown.push_delta(&sign);
        frame.push(entity_update(totem, &[shown.bytes()]));
    }
    frame
}
