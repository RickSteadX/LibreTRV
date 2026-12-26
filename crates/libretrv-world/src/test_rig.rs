//! What the src test modules' rigs share: made-up effect prefabs, the pieces of a hub of the
//! registry with made-up players, and the events a session is told.

use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::{
    Applies, BlockPalette, ClassInfo, DamageInfo, Effect, EffectBase, EffectDetail, Filter, Finder,
    MeleeShape, Modifier, PaletteEntry, Prefab, SpawnPrefabs, StatEffect, Trigger, prefab_key,
};
use libretrv_store::{AccountId, Actor, Store, WorldId};

use crate::abilities::AbilityInput;
use crate::ability_entities::ShotHit;
use crate::ability_entities::finder::CHUNK;
use crate::data::Data;
use crate::effects::Outcome;
use crate::events::{EntityId, EntityIds, Outgoing, SessionId, WorldEvent};
use crate::mobs::MobSeed;
use crate::registry::Registry;
use crate::{BlockCatalog, FlatWorlds, RegistryOptions, WorldContent, WorldFactory};

/// The made-up admin the rigs allow accounts and switch PvP as.
pub(crate) const ADMIN: Actor = Actor::Admin { uid: 1000, pid: 1 };

// made-up prefabs

/// A base of `duration` seconds, every other field at its default.
pub(crate) fn base(duration: f32) -> EffectBase {
    EffectBase {
        world_check: true,
        duration,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    }
}

/// An effect prefab of `component` at `path` on `base`.
pub(crate) fn prefab(path: &str, component: u64, base: EffectBase, detail: EffectDetail) -> Prefab {
    // A bare one shows a particle effect (0x2C), so that it is told.
    let shown = (component == 0x1D2).then_some(0x2C);
    Prefab {
        path: prefab_key(path),
        components: [component].into_iter().chain(shown).collect(),
        effect: Some(Effect {
            component,
            base,
            detail,
        }),
        ..Prefab::default()
    }
}

/// A mod of `amount` by `op` on `stat`, labelled `label`, its flags the default.
pub(crate) fn modifier(stat: i64, op: i64, amount: f32, label: &str) -> Modifier {
    Modifier {
        stat,
        op,
        amount,
        label: label.to_owned(),
        flags: Modifier::DEFAULT_FLAGS,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    }
}

/// A stat effect (0x110) of `duration` with `modifiers`.
pub(crate) fn stats(
    path: &str,
    duration: f32,
    modifiers: Vec<Modifier>,
    holder_is_source: bool,
) -> Prefab {
    prefab(
        path,
        0x110,
        base(duration),
        EffectDetail::Stats(StatEffect {
            modifiers,
            holder_is_source,
        }),
    )
}

/// A bare effect (0x1D2) of `duration`.
pub(crate) fn bare(path: &str, duration: f32) -> Prefab {
    prefab(path, 0x1D2, base(duration), EffectDetail::Bare)
}

/// A spawn-prefabs effect (0x11A) that never ends and spawns `spawns` at its holder, owner, team
/// and stats handed on, refused on a holder with one of `immunity`.
pub(crate) fn spawner(path: &str, spawns: &str, immunity: &[&str]) -> Prefab {
    let base = EffectBase {
        immunity: immunity.iter().map(|tag| (*tag).to_owned()).collect(),
        ..base(f32::MIN)
    };
    let spawn = SpawnPrefabs {
        spawn_type: 0,
        rank: 0,
        place: "Basic".to_owned(),
        random: None,
        ring: None,
        prefabs: vec![prefab_key(spawns)],
        stats: vec![1],
        field_14: Vec::new(),
        flags: [true, true, true, false, false, false],
        ..SpawnPrefabs::default()
    };
    prefab(path, 0x11A, base, EffectDetail::Spawn(spawn))
}

/// `effect` applied on its holder, cast by it.
pub(crate) fn by_holder(effect: &str) -> Applies {
    Applies {
        effect: prefab_key(effect),
        by_holder: true,
        ..Applies::default()
    }
}

/// A trigger's body on its holder that hears nothing and applies `applies`.
pub(crate) fn hearing(applies: Applies) -> Trigger {
    Trigger {
        applies,
        on_taken: false,
        on_taken_by_brain: false,
        on_dealt: false,
        on_death: false,
        on_critical: false,
        on_near_death: false,
        on_ally_death: false,
        on_aggro: false,
        on_kill: false,
        dead_tag: String::new(),
        on_fell: false,
        fell_unheard_effects: false,
        on_saved: false,
        on_low_victim: false,
        on_dealt_type: None,
        on_low: false,
        every: 1,
        dealt_tag: String::new(),
        blocked_tags: Vec::new(),
        on_healed: false,
        health_share: 0.0,
        on_begin: -1,
        removes_at_end: false,
        energy_at_most: None,
        energy_at_least: None,
        chance: 1.0,
        cooldown: 0.0,
        on_holder: true,
        unread: Vec::new(),
    }
}

/// A trigger (0x12C) of `effect` on its holder that never ends, cast by it, its event set by
/// `hears`.
pub(crate) fn trigger(path: &str, effect: &str, hears: impl FnOnce(&mut Trigger)) -> Prefab {
    let mut trigger = hearing(by_holder(effect));
    hears(&mut trigger);
    prefab(path, 0x12C, base(f32::MIN), EffectDetail::Trigger(trigger))
}

/// A finder within a sphere of `radius`, filtered by `filter` (a set's classes, or one plain
/// class), sorted by `sort`, keeping `count`, all of them for 0.
pub(crate) fn finder_of(count: u32, radius: f32, filter: &[&str], sort: &str) -> Finder {
    let members: Vec<Filter> = filter.iter().map(|class| Filter::class(class)).collect();
    Finder {
        count,
        source: CHUNK.to_owned(),
        shape: Some(MeleeShape::Sphere { radius }),
        bone: None,
        offset: [0.0; 3],
        types: vec![0, 44],
        everywhere: false,
        filter: match &members[..] {
            [one] => one.clone(),
            _ => Filter::Set { all: true, members },
        },
        sort: sort.to_owned(),
        sort_types: Vec::new(),
    }
}

/// A hit of `flat`, every other field at its default.
pub(crate) fn flat_hit(flat: i64) -> DamageInfo {
    DamageInfo {
        flat,
        ..DamageInfo::DEFAULT
    }
}

/// A begin of `item`'s use `counter` of `path`, its hit full.
pub(crate) fn begin(item: u64, counter: i64, path: &str) -> AbilityInput {
    AbilityInput::Begin {
        item,
        counter,
        path: path.into(),
        hit: ShotHit::Full,
    }
}

/// The end of the use `counter` of `path`, at once.
pub(crate) fn end(counter: i64, path: &str) -> AbilityInput {
    AbilityInput::End {
        counter,
        path: path.into(),
        until: None,
    }
}

/// The built-in data's chase speed (data/mobs.yaml's stat 8 x 0.1).
pub(crate) fn chase_speed() -> f32 {
    Data::builtin().tuning().ai.chase_speed()
}

/// The ground speed of `velocity`.
pub(crate) fn ground_speed(velocity: [f32; 3]) -> f32 {
    velocity[0].hypot(velocity[2])
}

/// The effect an apply added.
pub(crate) fn added(outcome: Option<&Outcome>) -> EntityId {
    match outcome {
        Some(Outcome::Added(id)) => *id,
        other => panic!("not added: {other:?}"),
    }
}

// a hub

/// The integration tests' palette: a plaza block mobs fall through and stone (index 3) they stand
/// on and bodies collide with.
pub(crate) fn palette() -> BlockPalette {
    let paths = [
        "placeable/block/color/blue_01",
        "placeable/block/color/red_01",
        "placeable/block/glass/black_01",
        "placeable/block/textured/stone_01",
    ];
    BlockPalette {
        entries: (0u32..)
            .zip(paths)
            .map(|(index, path)| PaletteEntry {
                index,
                path: path.to_owned(),
                block_type: None,
                flags: None,
                value: None,
                raw: [Some(u64::from(index) * 2), Some(0), Some(u64::from(index))],
            })
            .collect(),
    }
}

/// A made-up class `id`, no variant.
pub(crate) fn class(id: &str) -> ClassInfo {
    ClassInfo {
        id: id.into(),
        display_key: None,
        display_name: None,
        is_variant: false,
    }
}

/// The made-up account of `session`, allowed.
pub(crate) fn account(store: &mut Store, session: u64) -> AccountId {
    store
        .accounts()
        .allow(ADMIN, &format!("test-glyph-{session:04}"), Some("Tester"))
        .unwrap()
        .id
}

/// The flat worlds of `blocks`, the hub's ground about the origin and its spawn on it (as the
/// integration tests lay it out), so that mobs stand where they are born.
pub(crate) fn flat_hub(blocks: &BlockCatalog) -> FlatWorlds {
    let mut flat = FlatWorlds::new(blocks).unwrap();
    flat.hub.terrain.centre = [0, 0];
    flat.hub.terrain.surface_y = crate::provisional::FLAT_SURFACE_Y;
    flat
}

/// A registry of `content` and `factory`, its options at their defaults, ids from 1.
pub(crate) fn registry(
    content: Arc<WorldContent>,
    factory: impl WorldFactory + 'static,
) -> Registry {
    Registry::new(
        content,
        Box::new(factory),
        RegistryOptions::default(),
        EntityIds::new(1),
    )
}

/// `world`'s PvP switch on.
pub(crate) fn pvp(registry: &mut Registry, store: &mut Store, world: WorldId) {
    registry.set_pvp(store, ADMIN, world, true, None).unwrap();
}

/// How long the rig's mobs stand after their birth: the tests' timings hold them still for their
/// first ticks, where the data's wake (40 ms, seen) would set them moving.
pub(crate) const RIG_WAKE: std::time::Duration = std::time::Duration::from_millis(250);

/// `count` mobs of `seed` beside `session`'s player, born at `born`, standing [`RIG_WAKE`].
pub(crate) fn spawn(
    registry: &mut Registry,
    session: u64,
    seed: MobSeed,
    count: usize,
    born: Instant,
) -> Vec<EntityId> {
    let wake = seed.ai.wake.max(RIG_WAKE);
    let seed = seed.waking_after(wake);
    registry
        .spawn_mobs(SessionId(session), seed, count, born)
        .unwrap()
        .mobs
        .iter()
        .map(|mob| mob.entity)
        .collect()
}

// what is told

/// The events of `events` to `session`.
pub(crate) fn to(events: &[Outgoing], session: u64) -> Vec<&WorldEvent> {
    events
        .iter()
        .filter(|out| out.to == SessionId(session))
        .map(|out| &out.event)
        .collect()
}

/// The mobs hit among `told`, each with its hit's amount, in order.
pub(crate) fn hits(told: &[&WorldEvent]) -> Vec<(EntityId, f64)> {
    told.iter()
        .filter_map(|event| match event {
            WorldEvent::MobHit { mob, amount, .. } => Some((*mob, *amount)),
            _ => None,
        })
        .collect()
}

/// The players hurt among `told`, each with its hurt's amount, in order.
pub(crate) fn hurts(told: &[&WorldEvent]) -> Vec<(EntityId, f64)> {
    told.iter()
        .filter_map(|event| match event {
            WorldEvent::PlayerHurt { victim, amount, .. } => Some((*victim, *amount)),
            _ => None,
        })
        .collect()
}

/// The effects added among `told`, each its holder and prefab, in order.
pub(crate) fn adds<'a>(told: &[&'a WorldEvent]) -> Vec<(EntityId, &'a str)> {
    told.iter()
        .filter_map(|event| match event {
            WorldEvent::EffectAdded { holder, prefab, .. } => Some((*holder, prefab.as_str())),
            _ => None,
        })
        .collect()
}

/// The holders of the effects of `prefab` added among `told`, in order.
pub(crate) fn holders(told: &[&WorldEvent], prefab: &str) -> Vec<EntityId> {
    adds(told)
        .into_iter()
        .filter(|(_, path)| *path == prefab)
        .map(|(holder, _)| holder)
        .collect()
}
