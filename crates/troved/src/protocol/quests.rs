//! The Cursed Skulls' quests (`trove_world::skulls`): the assault quest a totem names, an entity
//! no prefab holds (FACT, the install's dumps), spawned whole beside its totem, and its changes.
//! The client follows the totem's 0x166 s1 f0 to it, takes its 0xC0 and asks its 0xEE whether it
//! may start, before it sends the Loot key's interaction or takes a hit (FACT, `FUN_14082d200`,
//! `FUN_1408287a0`). The forms are the official ones (OBSERVED, 21 of 21 totems in five captures
//! of three builds); the fields' meanings UNKNOWN unless marked.

use trove_codec::generated::exe_103_457 as wire;
use trove_codec::{Message, RawField, RawMessage, RawValue};
use trove_content::binfab::{Field, Object, Value, encode_sections};
use trove_content::varint::zigzag;
use trove_entity::{Body, Delta, EntityBuilder, Obj, UpdateBuilder, Val};
use trove_world::skulls::Stage;

use super::entities::{cell_fields, entity_update, transform};

/// The kind byte of a quest's entity, its totem's (OBSERVED; FACT, the totem's prefab).
const QUEST_KIND_BYTE: u8 = 0x4e;

/// The quest controller.
const CONTROLLER: u64 = 0xc0;

/// The assault quest: section 0 field 0 its trigger's prefab, 2 its cell; section 1 field 0 its
/// waves, 1 the current one, below 0 before its start and after its end (FACT, the client takes
/// the Loot key only then, `FUN_1403c66c0`).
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
/// assault quest, its team and its tag, in the official order; the official one's region, map
/// marks, chests and the components after its tag are left out (ours: the client's check reads
/// none, FACT `FUN_14082d200`).
#[must_use]
pub fn quest_spawn(quest: u64, trigger: &str, at: [i32; 3], waves: &[Vec<String>]) -> RawMessage {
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
    let fields = [
        (0, 0, Val::Str(trigger.to_owned())),
        (0, 1, Val::Str(String::new())),
        (0, 2, Val::Ints(at.map(i64::from).to_vec())),
        (1, 0, Val::Map(waves.collect())),
        (1, 2, Val::F32(RADIUS)),
        (1, 4, Val::Str(CIRCLE.to_owned())),
    ];
    let texts = TEXTS.map(|(num, text)| (1, num, Val::Str(text.to_owned())));
    for (section, num, value) in fields.into_iter().chain(texts) {
        assault.set_in(section, num, value).expect(IN_SCHEMA);
    }
    let mut tags = Body::new(0xd4).expect(IN_SCHEMA);
    tags.set(0, Val::List(vec![Val::Str(TAG.to_owned())]))
        .expect(IN_SCHEMA);
    let mut entity = EntityBuilder::new(QUEST_KIND_BYTE, quest.cast_signed());
    entity
        .push_raw(0x00, own)
        .push(&transform(position, None, None))
        .push_default(CONTROLLER)
        .expect(IN_SCHEMA)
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
/// `WORLD_ENTITY_UPDATE` of the quest's 0xEE s1 f1, the wave or -1, then of the totem's sign, 0xCE
/// f2 true while a wave runs; once it ended, of the quest alone, 0xC0 f12 true before the -1
/// (OBSERVED: s1 f1 0 and the sign's true in the first wave's frame, s1 f1 1 at the next, 0xC0 f12
/// and -1 at the end). A wipe's -1 and false are ours (FACT, the client takes the Loot key again
/// at -1).
#[must_use]
pub fn quest_change(quest: u64, totem: u64, stage: Stage) -> Vec<RawMessage> {
    let wave = match stage {
        Stage::Wave(wave) => i64::try_from(wave).ok(),
        Stage::Waiting | Stage::Ended => None,
    };
    let current = wave.unwrap_or(-1);
    let mut run = UpdateBuilder::new();
    if stage == Stage::Ended {
        let mut controller = Delta::new(CONTROLLER).expect(IN_SCHEMA);
        controller.set(12, Val::Bool(true)).expect(IN_SCHEMA);
        run.push_delta(&controller);
    }
    let mut assault = Delta::new(ASSAULT).expect(IN_SCHEMA);
    assault.set_in(1, 1, Val::Int(current)).expect(IN_SCHEMA);
    run.push_delta(&assault);
    if stage == Stage::Ended {
        return vec![entity_update(quest, &[run.bytes()])];
    }
    let mut sign = Delta::new(SIGN).expect(IN_SCHEMA);
    sign.set(2, Val::Bool(wave.is_some())).expect(IN_SCHEMA);
    let mut shown = UpdateBuilder::new();
    shown.push_delta(&sign);
    vec![
        entity_update(quest, &[run.bytes()]),
        entity_update(totem, &[shown.bytes()]),
    ]
}
