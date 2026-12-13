//! The follower NPC of a player's companion in a cave on the wire (G8b;
//! `libretrv_world::geode::companion` keeps its state): the frames of [`CompanionEvent`]. Its
//! moves are the allies' (`AllyMoved`, `protocol::ally_motion`), its removal an ally's
//! (`AllyGone`, `WORLD_ENTITY_POSITION` with its cell), its children's effects the engine's.
//!
//! - **Spawn** (OBSERVED companions-eggs §3, the entry and four swaps byte for byte but ids):
//!   `WORLD_SPAWN_ENTITY` in the asset form, its NPC prefab, over it 0x2E f0 its place (none at
//!   the entry), 0x56 f15 its home's block (0 at the entry) and f26 0, 0x0C f0 its player, 0xD4
//!   `playerally`, 0x0E f0 companion.yaml's `base_stats`, 0x0A f11 `rigid`, 0xDE f1 0x9E's index
//!   and 0x9E's `states`; the cell of its place (none at the entry).
//! - **First update**, in the spawn's frame: 0x58 f0 8, 0x26 f1 its ground, the npcmovement slow
//!   of an ally's activation (tuning.yaml `ai.walk_slow`), 0x9E f0 its state.
//! - **State**: 0x9E f0; **place**: 0x2E f0.
//! - **Its item's NPC**: the player's 0x3AA item patched in place, 0x378 f1 the NPC; at the entry
//!   the own entity's item carries it ([`named`]).

use libretrv_codec::RawMessage;
use libretrv_entity::{Body, BuildError, Delta, Obj, UpdateBuilder, Val, wires};
use libretrv_world::EntityId;
use libretrv_world::data::Data;
use libretrv_world::geode::GeodeData;
use libretrv_world::geode::companion::{CompanionData, CompanionEvent, Form};
use libretrv_world::inventory::ContainerKind;
use libretrv_world::stats::STAT_COUNT;
use tracing::error;

use crate::protocol;
use crate::world::host::{Delivery, Via};

/// The item component naming a companion's NPC: f1 its entity (FACT, index 444).
const NPC_COMPONENT: u64 = 0x378;
/// The locomotion state of a standing NPC (OBSERVED, a mob's and an ally's activation).
const STANDING: i64 = 8;

fn data() -> &'static CompanionData {
    &GeodeData::builtin().companion
}

/// The frames of `event`, each one on the world connection, reliable; `world` gives the walking
/// slow.
pub(in crate::world::host) fn frames(
    event: &CompanionEvent,
    world: &Data,
) -> Vec<(Vec<RawMessage>, Via)> {
    match message(event, world) {
        Ok(message) => vec![(vec![message], Via::World(Delivery::Reliable))],
        Err(error) => {
            // The event's types rule this out; a bug.
            error!(%error, "a companion follower's frame could not be built");
            Vec::new()
        }
    }
}

/// The message of `event` (module docs).
fn message(event: &CompanionEvent, world: &Data) -> Result<RawMessage, BuildError> {
    match event {
        CompanionEvent::Spawned {
            follower,
            owner,
            npc,
            form,
        } => spawn(follower.0, owner.0, npc, *form),
        CompanionEvent::First {
            follower,
            ground,
            state,
        } => {
            let mut stand = Body::new(wires::GROUND)?;
            stand.set(1, Val::Int(*ground))?;
            let mut run = UpdateBuilder::new();
            run.push(&stand)
                .push_delta(&protocol::walk_slow(Some(world.tuning().ai.walk_slow)))
                .push_delta(&state_delta(*state)?);
            let motion = protocol::mob_motion_component(STANDING);
            Ok(protocol::entity_update(follower.0, &[motion, run.bytes()]))
        }
        CompanionEvent::State { follower, state } => {
            let mut run = UpdateBuilder::new();
            run.push_delta(&state_delta(*state)?);
            Ok(protocol::entity_update(follower.0, &[run.bytes()]))
        }
        CompanionEvent::Placed { follower, at } => {
            let mut run = UpdateBuilder::new();
            run.push_delta(&place(*at)?);
            Ok(protocol::entity_update(follower.0, &[run.bytes()]))
        }
        CompanionEvent::Named {
            player,
            slot,
            size,
            npc,
        } => {
            let changes = vec![named(*npc)?];
            let item = Val::Obj(Obj::new().with(0, Val::Patch { changes }));
            let mut held = Delta::new(protocol::container_wire(ContainerKind::Modules))?;
            let (count, at) = (u64::try_from(*size), u64::try_from(*slot));
            held.set_index_in(0, 0, count.unwrap_or(0), at.unwrap_or(0), item)?;
            let mut run = UpdateBuilder::new();
            run.push_delta(&held);
            Ok(protocol::entity_update(player.0, &[run.bytes()]))
        }
    }
}

/// The companion item's 0x378 f1 `npc`, its follower: in place, or over its prefab at the entry
/// (`super::explorer::dress_items`).
///
/// # Errors
///
/// [`BuildError`] when the schema lacks the field, a bug here.
pub(in crate::world::host) fn named(npc: EntityId) -> Result<(u64, Vec<u8>), BuildError> {
    let mut named = Delta::new(NPC_COMPONENT)?;
    // The id's eight bytes as they are.
    named.set_in(0, 1, Val::I64(npc.0 as i64))?;
    Ok((NPC_COMPONENT, named.encode()))
}

/// 0x9E f0 `state`.
fn state_delta(state: i64) -> Result<Delta, BuildError> {
    let mut states = Delta::new(wires::FOLLOW_BEHAVIOUR)?;
    states.set_observed(0, 0, Val::Int(state))?;
    Ok(states)
}

/// 0x2E f0 `at`.
fn place(at: [f32; 3]) -> Result<Delta, BuildError> {
    let mut moved = Delta::new(wires::TRANSFORM)?;
    moved.set(0, Val::Floats(at.to_vec()))?;
    Ok(moved)
}

/// The follower `follower` of the player `owner`, of the NPC prefab `npc`, in `form` (module docs).
fn spawn(follower: u64, owner: u64, npc: &str, form: Form) -> Result<RawMessage, BuildError> {
    let data = data();
    let (at, home) = match form {
        Form::Entry => (None, [0; 3]),
        // `as` saturates; places in a world are far inside the range.
        Form::At(at) => (Some(at), at.map(|v| v.floor() as i64)),
    };
    let mut run = UpdateBuilder::new();
    if let Some(at) = at {
        run.push_delta(&place(at)?);
    }
    let mut ai = Body::new(wires::AI)?;
    ai.set(15, Val::Ints(home.to_vec()))?
        .set(26, Val::F32(0.0))?;
    let mut team = Delta::new(wires::TEAM)?;
    team.set(0, Val::I64(i64::try_from(owner).unwrap_or(i64::MAX)))?;
    let mut tags = Delta::new(wires::TAGS)?;
    tags.set(1, Val::List(vec![Val::Str(protocol::ALLY_TAG.to_owned())]))?;
    let mut stats = Delta::new(wires::STATS)?;
    for (&index, &value) in &data.base_stats {
        stats.set_index(0, STAT_COUNT as u64, index, Val::F32(value))?;
    }
    let mut body = Delta::new(wires::RIGID_BODY)?;
    body.set(11, Val::Int(data.rigid))?;
    let mut host = Delta::new(wires::BEHAVIOUR_HOST)?;
    host.set(1, Val::Int((wires::FOLLOW_BEHAVIOUR / 2) as i64))?;
    let mut states = Delta::new(wires::FOLLOW_BEHAVIOUR)?;
    for (&key, name) in &data.states {
        let state = Obj::new()
            .with(0, Val::Str(name.clone()))
            .with(1, Val::Obj(Obj::new()));
        states.insert_entry(0, key, Val::Obj(state))?;
    }
    run.push(&ai)
        .push_delta(&team)
        .push_delta(&tags)
        .push_delta(&stats)
        .push_delta(&body)
        .push_delta(&host)
        .push_delta(&states);
    // No cell at the entry: the cell fields of the origin are left out (`protocol::object_spawn`).
    Ok(protocol::object_spawn(
        follower,
        npc,
        run.bytes(),
        at.unwrap_or([0.0; 3]),
    ))
}
