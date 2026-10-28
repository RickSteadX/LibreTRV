//! The world host's encode table: the frames that tell a player of each of trove-world's
//! events, and what the other players are shown of a player and of its class switches.
//!
//! # Events on the wire
//!
//! [`WorldHost::encode`] is the one place that turns trove-world's events into frames: for an
//! event and a player it names, the frames in order, each with its delivery, the connection it
//! takes and whether a full outbox drops it (lossy) or closes the connection (reliable,
//! [`Delivery`]), and [`WorldHost::route`] delivers them. A player who enters gets the frames of
//! its join for its world connection in its entry, after `WORLD_LOCAL_PLAYER_LOADED`: the players
//! present, then the placed objects in the columns it holds ([`Registry::show_objects`]) and the
//! world's mobs ([`Registry::show_mobs`]).
//!
//! | trove-world event | Frame | Delivery | Source |
//! |---|---|---|---|
//! | `Joined` | nothing: the entry sends `WORLD_LOCAL_PLAYER_LOADED` | | P1 |
//! | `PlayerSpawned` | `WORLD_PLAYER_FULL_DATA` ([`protocol::player_full_data_of`]) with the entity the hub entry builds for the others of the player ([`HubEntry::others_entity`]: its own entity without what only its owner gets), for its name, class, position, facing, current health, the ability ids its own entity got and the local account id it carries; nothing for a class without a wire number | world, reliable | OBSERVED message; the entity inside INFERRED |
//! | `PlayerDespawned` | `WORLD_PLAYER_REMOVED` 0x0AA401B5 ([`protocol::player_removed`]) | world, reliable | OBSERVED |
//! | `PlayerMoved` | `WORLD_ENTITY_UPDATE` with the transform component ([`protocol::transform_update`]) of a player another has just come into range of: where it stands and faces. The mover's own update is its tick's (the host's module docs) | world, lossy | OBSERVED |
//! | `ClassChanged` | nothing here: the host sends a switch's changes itself to the players the event names ([`WorldHost::switch_class`], [`WorldHost::purchase_class`]): a `WORLD_ENTITY_UPDATE` ([`protocol::entity_update`]) of what the switch changed in place ([`HubEntry::changes`]: the bar's delta of the class's items, each new one with a fresh id, every other item kept with its slot and id, the bindings' delta, the animation set, the rig, the head's scale and their view of the class progression), in the order of the official update ([`class_switch_update`], [`CLASS_CHANGE_ORDER`]); never a `SetClass`. The switcher gets [`protocol::class_switch_reply`] and its own update ([`ClassSwitch::own`]) from its connection (`crate::world::game`) | world, reliable | OBSERVED messages, order and which items stay (every switch of the goldens); the rest of the update's content INFERRED |
//! | `BlocksChanged` | `MAPDATA_BLOCK_CHANGE` per chunk ([`crate::world::build::block_changes`]), the cells as the world shows them ([`WorldHost::cells_at`]), several in a frame of up to [`crate::world::build::MAP_FRAME_BYTES`] | map data, reliable | OBSERVED message; the lists INFERRED (H-A) |
//! | `BlockDamaged` | `MAPDATA_BLOCK_DAMAGE` with the amount, the power of what hit (the block tool's [`crate::world::build::BLOCK_TOOL_POWER`], an attack's, a mount's) and the hitter ([`protocol::block_damage`]) | map data, lossy | OBSERVED form (s1-gameplay-messages section 6; mining.md section 1.5) |
//! | `BlockRegrown` | `MAPDATA_BLOCK_DAMAGE` with the negative damage, without power or hitter ([`protocol::block_damage`]) | map data, lossy | OBSERVED (s1-gameplay-messages section 6.2) |
//! | `CornerstonePlaced`, `CornerstoneRemoved` | nothing yet | | S7c |
//! | `ObjectPlaced` | the form-A `WORLD_SPAWN_ENTITY` of a placed object, its transform alone ([`protocol::placed_object_spawn`]), with the entity id trove-world gave it the first time it showed it ([`trove_world::ObjectView::entity`]); trove-world sends it to the players who hold its map column ([`trove_world::Instance::has_column`]) | world, reliable | OBSERVED form (one placement in S1); the prefab rule, docs/research/s9-map-columns.md section 14 |
//! | `ObjectRemoved` | the cell as air, as `BlocksChanged` shows it; then `WORLD_ENTITY_POSITION` with the object's cell ([`protocol::object_despawn`]) and the entity id it was shown with, nothing for an object nobody was shown | map data, reliable; then world, reliable | OBSERVED form for mobs; INFERRED for objects (D5) |
//! | `ColumnsDue` | per column, its `WORLD_MAP_DATA` ([`protocol::encoded_column_with`]) as the world's instance encodes it ([`trove_world::Instance::column`]) in the variant the event names, with the column's block-entity updates, each in a frame of its own; the placed objects in them follow as `ObjectPlaced` | map data, reliable | OBSERVED form (s9-map-columns sections 1 and 8) |
//! | `MobSpawned` | the form-A `WORLD_SPAWN_ENTITY` ([`protocol::object_spawn`]) whose override list the mob catalog builds over the mob's prefab ([`MobCatalog::birth`]), with the hub's biome tag | world, reliable | OBSERVED (s7-spawn-and-chat sections 3 and 5) |
//! | `MobActivated` | `WORLD_ENTITY_UPDATE` with the activation ([`protocol::object_activation`], [`MobCatalog::activation`]) | world, reliable | OBSERVED (section 4.1) |
//! | `MobMoved` | `SetRotationLocal`, `SetVelocity`, the locomotion update with where the mob looks against its facing ([`protocol::mob_locomotion`]) and the transform, in one frame ([`protocol::mob_motion`]) | world, reliable: a lost stop leaves the mob walking on | OBSERVED forms (s8-mob-motion section 4.1); the states FACT and OBSERVED (`mob_locomotion`) |
//! | `MobPosition` | the transform with position, velocity and facing ([`protocol::mob_position`]) | world, lossy | OBSERVED |
//! | `MobShot` | the bullet's form-A `WORLD_SPAWN_ENTITY` with the shooter in field 6 ([`protocol::bullet_spawn`]): its prefab and lifetime the data's shot (data/mobs.yaml, `trove_world::data::Shot`), the world's time from its clock ([`WorldHost::world_time`]), facing its way | world, reliable | OBSERVED form (every mob bullet of S1, s8-mob-attacks section 8.2) |
//! | `BulletStopped` | `SetVelocity` on the bullet ([`protocol::set_velocity`]), the velocity along its way that takes it to where it stops within a tick | world, reliable: the client carries the bullet on without it | OBSERVED (in the hit's frame, scaled down to the impact, 5 of 5 of the firefly's bullets) |
//! | `BulletGone` | `WORLD_ENTITY_POSITION` with the bullet's cell ([`protocol::object_despawn`]) | world, reliable | OBSERVED (the bullet that hit, removed in the next frame, 5 of 5) |
//! | `MobVelocity` | `SetVelocity` alone ([`protocol::set_velocity`]): each tick of a fall, the landing, a block that stopped an axis | world, reliable: the client carries the mob along its last velocity, so a lost landing would sink it | OBSERVED forms (s8-mob-motion section 7) |
//! | `MobPace` | `WORLD_ENTITY_UPDATE` with the 0x0E walking slow alone, off to run and on, at the shooter's factor, to walk ([`protocol::mob_pace`]) | world, reliable: the client moves the mob at the pace it gives | the delta and the firefly's ×0.4 OBSERVED; its use between a shooter's tactics INFERRED |
//! | `MobCast` | `WORLD_ENTITY_UPDATE` with the 0x0E slow of a shot, from the mob's ability, added at the shot or removed when it ends ([`protocol::mob_cast`]) | world, reliable | OBSERVED (each of the firefly's shots in S1) |
//! | `MobTurned` | `SetRotationLocal` ([`protocol::rotation_local`]) | world, lossy | OBSERVED |
//! | `MobState` | the AI state's update ([`protocol::mob_state`]) | world, reliable | OBSERVED (s8-mob-motion section 3.3) |
//! | `MobAttack` | `UseItemInSlot (0)` ([`protocol::mob_attack`]) | world, reliable | OBSERVED (s8-mob-attacks section 2.1) |
//! | `MobHealed`, `MobHealth` | the health bar's update ([`protocol::health_update`]) | world, reliable | OBSERVED form |
//! | `MobHit` | `SetHealthLocal`, `DamageReceived`, at death `PlayDyingEffects` (and `SetVelocity` 0 for a mob that was moving), the attacker's own client `QueueCombatText` and `OnDamageDealt`, then the state or health update, in one frame | world, reliable | OBSERVED forms and receivers (s8-combat sections 4, 5 and 8) |
//! | `MobRemoved` | `WORLD_ENTITY_POSITION` ([`protocol::object_despawn`]) | world, reliable | OBSERVED (s7-spawn-and-chat section 4.3) |
//! | `PlayerHurt` | `SetHealthLocal`, `DamageReceived` and `CancelFishing` on the player; for a mob's hit the victim's own client also gets the mob's `OnDamageDealt`, for a PvP hit the attacker's its combat text, in one frame | world, reliable | OBSERVED for a mob's hit (s8-mob-attacks section 4); PvP ours |
//! | `PlayerHurt` that kills | the same, led for the victim's own client by `OnDeathSave` | world, reliable | the PS4 server stub's death capture (docs/research/ps4-stub.md section 4), INFERRED for PC |
//! | `PlayerDied` | `PlayDyingEffects` and `OnPlayerDeath` on the player, then the death update ([`protocol::death_update`]); the victim's own client also gets `ShowDeathUI (true)` before `OnPlayerDeath`, which shows its death screen, in one frame | world, reliable | the stub's order and forms, INFERRED for PC; `ShowDeathUI` and what the death events do FACT (ps4-stub.md section 4) |
//! | `Knockout` (`world.player_death: off`) | the health bar full, and for the victim's own client `SetHealthLocal` and `TeleportTo` the spawn, in one frame after its `PlayerHurt` | world, reliable | ours (docs/showcase.md, D11) |
//! | `ExperienceGained` | to the others, after a level up: `ApplyLevelUpEffects (level, 0)` ([`protocol::apply_level_up_effects`]) and, when the level changes their view, an update of what it changes in place (`WorldHost::level_up_seen`, `HubEntry::changes`: the abilities it unlocks as new items under fresh ids, every other item kept with its id, the skin of the level); the own client's frames come from the host after the kill (`WorldHost::progress_made`): `GrantExperience (amount)`, then the class progression, or after a level up `ApplyLevelUpEffects` and the same changes with the class progression | world, reliable | the forms OBSERVED (S1's kill frames, s8-combat section 4; level ups on other players); the in-place update ours, after the official answer to `Equip`: a rebuild under fresh ids crashed the real client while an ability ran (FACT, docs/research/client-crashes.md) |
//! | `RespawnAllowed` | the respawn gate open ([`protocol::respawn_gate_open`]), to the dead player's own client, whose death screen's key then asks to respawn | world, reliable | FACT, the client's gate; when, ours |
//! | `PlayerRespawned` | to the player's own client the gate closed, `TeleportTo` the spawn, the ground kind 59, `OnPlayerResurrect`, `SetHealthLocal` at its most, the ground kind 0, `ShowDeathUI (false)` and what the death update changed put back ([`protocol::alive_update`]); to the others `OnPlayerResurrect`, the health bar full and the same put back; in one frame | world, reliable | the stub's respawn, INFERRED for PC; the put-back and `ShowDeathUI (false)` ours |
//! | `HealthRegenerated` | the health bar's update | world, lossy; reliable for the step to full health, which ends the updates | OBSERVED cadence (s8-mob-attacks section 5) |
//! | `EquipmentChanged` | `WORLD_ENTITY_UPDATE` of the player with the changed containers' slots, the quick slots that followed, 0x84 field 0's elements of the slot types bound anew and the stats' delta ([`protocol::equipment_change`]): to the owner every changed slot, to the others the slots of the containers they are shown, as trove-world addressed them | world, reliable | OBSERVED order of the others' equips (docs/research/gear-items.md section 3.4); the own form INFERRED the same until capture shot 1 |
//! | `StatsChanged` | `WORLD_ENTITY_UPDATE` of the player with a delta of its stats 0x0E: the modifier keys that went, the entries that came and the map's size, the context when it changed ([`protocol::stats_update`]), to every player present | world, reliable | FACT fields, OBSERVED delta form (the `protocol::stats` module's docs) |
//! | `InventoryChanged` | `WORLD_ENTITY_UPDATE` of the player with a delta of each container that changed, its size and the slots trove-world named, then the quick slots that followed ([`protocol::inventory_update`]): to the owner every changed slot, to the others the slots of the containers they are shown, as trove-world addressed them | world, reliable | OBSERVED forms (docs/research/gear-inventory.md sections 2.6 and 3.1) |
//! | `PowerRankChanged` | nothing: the client computes the power rank from the stats (0x0E) the change that raised it sends | | FACT (docs/research/gear-items.md section 8.1) |
//! | `LootCollected` | in one frame, the cube's form-B `WORLD_SPAWN_ENTITY` of kind 46 at where the loot fell ([`protocol::loot_cube_spawn`]), its toss `SetVelocity` ([`protocol::set_velocity`]) and its collection by its owner, a `WORLD_ENTITY_UPDATE` of its own section's collector and flight time ([`protocol::loot_cube_collected`]) | world, reliable | OBSERVED forms (every cube of a mined ore in the capture of 2026-10-26; docs/research/gear-inventory.md section 5.5); one toss where the official server streamed a few, ours |
//! | `ChestChanged` | `WORLD_ENTITY_UPDATE` of the chest with its FlatInventory's (0x16) changed slots ([`protocol::chest_update`]) | world, reliable | ours (no golden holds a community chest; the slot form is a player container's, OBSERVED) |
//! | `AllySpawned` | the ally's form-A `WORLD_SPAWN_ENTITY` of its NPC prefab with its transform, its player in 0x0C and the ally tag ([`protocol::ally_spawn`]) | world, reliable | OBSERVED form (S1's 94 form-A ally spawns; the tag STUB) |
//! | `AllyMoved` | as a mob's start or stop ([`protocol::mob_motion`]) | world, reliable | OBSERVED (S1's allies moved as mobs) |
//! | `AllyGone` | `WORLD_ENTITY_POSITION` with its cell ([`protocol::object_despawn`]) | world, reliable | INFERRED (a mob's removal) |
//! | `LootSpawned` | the cube's form-B `WORLD_SPAWN_ENTITY` of kind 46 with its own section's field 7 false and its item's own values ([`protocol::loot_cube_spawn`]) and its toss `SetVelocity` | world, reliable | OBSERVED forms (S1's 57 cubes that did not collect themselves; gear-inventory.md section 5.2) |
//! | `LootPickedUp` | the cube's collection by its looter, as for `LootCollected` ([`protocol::loot_cube_collected`]) | world, reliable | OBSERVED (S1: 1.75 to 11.75 s after the spawn, once the player looted) |
//! | `LootGone` | `WORLD_ENTITY_POSITION` with the cube's cell ([`protocol::object_despawn`]) | world, reliable | OBSERVED (121 to 366 ms after the collection, its flight and the way) |
//! | `LootNoticed` | `OnQueuedText` to the owner with the items' name keys and counts ([`protocol::queued_text`]) | world, reliable | OBSERVED form; the second's wait INFERRED (the official notices came 0.2 to 2 s after a collection) |
//!
//! The events about a player (`PlayerSpawned`, `PlayerDespawned`, `PlayerMoved`, `ClassChanged`,
//! `PlayerHurt`, `PlayerDied`, `PlayerRespawned`, `Knockout`, `HealthRegenerated`,
//! `InventoryChanged`, `EquipmentChanged`, `StatsChanged`) reach only the players it is shown to
//! ([`WorldHost::shown_to`]): a hidden puppet, its hits and its health stay among the puppets. A
//! puppet has no map-data connection: what the table sends there does not reach it.
//!
//! Cornerstones are reachable as domain operations ([`WorldHost::place_cornerstone`] and the
//! methods next to it, exposed through [`crate::world::ops::WorldOps`]) without a wire binding:
//! their messages are unknown until S7c (docs/flows.md section 8).

use std::time::Duration;

use tracing::{debug, error, warn};
use trove_codec::RawMessage;
use trove_entity::UpdateBuilder;
use trove_world::{EntityId, MobView, ObjectView, PlayerView, Progress, SessionId, WorldEvent};

use super::mapdata::column_message;
use super::{Delivery, Member, WorldHost};

/// What each player's equip changed of its look, by its entity id: the overrides of its styled
/// class inventory pieces and its look's deltas (`WorldHost::look_change`), worked out once before
/// the equip's events are encoded for their recipients.
pub(super) type Looks =
    std::collections::BTreeMap<u64, (protocol::SlotOverrides, protocol::LookDelta)>;
use crate::protocol;
use crate::world::content::{HUB_TAG, MobCatalog, OwnIds, PlayerProfile};

/// Where the encode table sends a frame ([`WorldHost::encode`], the module docs' Delivery
/// column): on the player's world connection or on its map-data connection, each as [`Delivery`]
/// says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Via {
    /// The world connection's outbox ([`Join::outbox`]); for a player entering, in what its join
    /// returns.
    World(Delivery),
    /// The map-data connection's outbox ([`Join::map`]); a puppet has none and gets nothing.
    Map(Delivery),
}

/// A mob's AI state as its wire form names it ([`protocol::mob_state`]), a give-up's slow
/// `walk_slow`.
fn wire_state(state: trove_world::MobState, walk_slow: f32) -> protocol::MobState {
    match state {
        trove_world::MobState::Idle => protocol::MobState::Idle,
        trove_world::MobState::Chase { target } => protocol::MobState::Chase { target: target.0 },
        trove_world::MobState::GiveUp => protocol::MobState::GiveUp { slow: walk_slow },
        trove_world::MobState::Dead => protocol::MobState::Dead,
    }
}

/// How a hit came, as `DamageReceived` shows it ([`protocol::HitKind`]): a player's swing or
/// ability is a melee hit, a shot or a mob's swing the other kind (OBSERVED, s8-combat section
/// 4.2, s8-mob-attacks section 4.1).
fn wire_kind(kind: trove_world::HitKind) -> protocol::HitKind {
    match kind {
        trove_world::HitKind::Swing | trove_world::HitKind::Ability => protocol::HitKind::Melee,
        trove_world::HitKind::Shot | trove_world::HitKind::Mob => protocol::HitKind::Other,
    }
}

/// The frame of a player's hit on the mob `mob` ([`WorldEvent::MobHit`]; module docs): to every
/// player `SetHealthLocal` and `DamageReceived` on the mob, at its death `PlayDyingEffects` and, for
/// a mob that was moving, its stop; then its updates (its state, or its health bar). The attacker's
/// own client (`own`) gets the numbers between the two, `QueueCombatText` and `OnDamageDealt`
/// (OBSERVED forms and receivers, s8-combat sections 4, 5 and 8).
#[allow(clippy::too_many_arguments)]
fn mob_hit_frame(
    mob: u64,
    attacker: u64,
    kind: trove_world::HitKind,
    health_after: f64,
    died: bool,
    provoked: bool,
    amount: f64,
    critical: bool,
    yaw: f32,
    stopped: Option<[f32; 3]>,
    own: bool,
) -> Vec<RawMessage> {
    let mut frame = vec![
        protocol::set_health_local(mob, health_after.round() as i64),
        protocol::damage_received(mob, attacker, wire_kind(kind)),
    ];
    let mut updates = Vec::new();
    if died {
        frame.push(protocol::play_dying_effects(mob, yaw));
        if let Some(at) = stopped {
            // It stops where it fell rather than slide on until its removal.
            frame.push(protocol::set_velocity(mob, [0.0; 3]));
            updates.push(protocol::mob_position(mob, at, [0.0; 3], yaw));
        }
        updates.push(protocol::mob_state(mob, protocol::MobState::Dead));
    } else {
        if provoked {
            updates.push(protocol::mob_state(
                mob,
                protocol::MobState::Chase { target: attacker },
            ));
        }
        updates.push(protocol::health_update(mob, health_after));
    }
    if own {
        let amount = amount.round() as i64;
        frame.push(protocol::queue_combat_text(attacker, mob, amount, critical));
        frame.push(protocol::on_damage_dealt(attacker, mob, amount));
    }
    frame.extend(updates);
    frame
}

/// The frame of a player's hit on a dungeon's chest ([`WorldEvent::PropHit`]): to every player
/// `SetHealthLocal` and `DamageReceived` on the chest, then its health bar, or at 0
/// `PlayDyingEffects` (OBSERVED, S1's chest: these forms at each of its three hits, its health
/// bar 0.24 s after the second; no combat text).
fn prop_hit_frame(
    chest: u64,
    attacker: u64,
    kind: trove_world::HitKind,
    health_after: u8,
) -> Vec<RawMessage> {
    let mut frame = vec![
        protocol::set_health_local(chest, i64::from(health_after)),
        protocol::damage_received(chest, attacker, wire_kind(kind)),
    ];
    if health_after == 0 {
        frame.push(protocol::play_dying_effects(chest, 0.0));
    } else {
        frame.push(protocol::health_update(chest, f64::from(health_after)));
    }
    frame
}

/// The frame of a hit on the player `victim` ([`WorldEvent::PlayerHurt`]; module docs):
/// `SetHealthLocal`, `DamageReceived` and `CancelFishing` on the player to every player who sees
/// it; a mob's hit adds the mob's `OnDamageDealt` for the victim's own client (`own_victim`), a
/// player's hit in a PvP world the attacker's combat text for the attacker's (`own_attacker`), as
/// after hitting a mob (OBSERVED forms and receivers for a mob's hit, s8-mob-attacks section 4).
#[allow(clippy::too_many_arguments)]
fn player_hurt_frame(
    victim: u64,
    attacker: u64,
    kind: trove_world::HitKind,
    health_after: f64,
    amount: f64,
    critical: bool,
    own_victim: bool,
    own_attacker: bool,
) -> Vec<RawMessage> {
    let mut frame = vec![
        protocol::set_health_local(victim, health_after.round() as i64),
        protocol::damage_received(victim, attacker, wire_kind(kind)),
        protocol::cancel_fishing(victim),
    ];
    let amount = amount.round() as i64;
    if kind == trove_world::HitKind::Mob {
        if own_victim {
            frame.push(protocol::on_damage_dealt(attacker, victim, amount));
        }
    } else if own_attacker {
        frame.push(protocol::queue_combat_text(
            attacker, victim, amount, critical,
        ));
        frame.push(protocol::on_damage_dealt(attacker, victim, amount));
    }
    frame
}

/// The components the official update of a class switch leads with, in its order: the ability bar
/// 0x194, the class inventory 0x1C0, the animation player 0x52, the model rig 0x50, the equipment
/// 0x84 and the class progression 0x14, to the switcher and to the others alike (OBSERVED,
/// docs/research/s1-gameplay-messages.md section 4.3).
const CLASS_CHANGE_ORDER: [u64; 6] = [0x194, 0x1c0, 0x52, 0x50, 0x84, 0x14];

/// `components` in the order of [`CLASS_CHANGE_ORDER`], those it does not name after them in the
/// order they came: in the official update they follow the leading ones, in an order nobody
/// recorded (INFERRED).
fn in_class_change_order(mut components: Vec<(u64, Vec<u8>)>) -> Vec<(u64, Vec<u8>)> {
    components.sort_by_key(|(wire, _)| {
        CLASS_CHANGE_ORDER
            .iter()
            .position(|leading| leading == wire)
            .unwrap_or(CLASS_CHANGE_ORDER.len())
    });
    components
}

/// `WORLD_ENTITY_UPDATE` of `entity` with the `(wire, body)` pairs of a class switch, framed in
/// the order of the official update ([`CLASS_CHANGE_ORDER`]): what the others get of a switch
/// ([`WorldHost::class_change`]), and the update a built player's own entity gets with it
/// (`crate::world::game`).
pub(crate) fn class_switch_update(entity: u64, components: Vec<(u64, Vec<u8>)>) -> RawMessage {
    let mut run = UpdateBuilder::new();
    for (component, body) in in_class_change_order(components) {
        run.push_raw(component, body);
    }
    protocol::entity_update(entity, &[run.bytes()])
}

/// The form-A spawn of the placed object `object` ([`protocol::placed_object_spawn`]), with the
/// entity id trove-world gave it when it first showed it ([`ObjectView::entity`]); `None` for one
/// without, which trove-world never shows.
fn object_spawn(object: &ObjectView) -> Option<RawMessage> {
    let entity = object.entity?;
    Some(protocol::placed_object_spawn(
        entity.0,
        &object.path,
        object.cell.to_array(),
        object.rotation,
    ))
}

impl WorldHost {
    /// The encode table (module docs): the frames that tell the player of `to` of `event`, in
    /// order, each with the connection it takes and how it is delivered; none for an event without
    /// a wire form. The numbers of a hit go to the attacker's own client, a mob's damage dealt and
    /// what only a dying or respawning player is told to the victim's.
    pub(super) fn encode(
        &self,
        event: &WorldEvent,
        to: SessionId,
        looks: &Looks,
    ) -> Vec<(Vec<RawMessage>, Via)> {
        let own = |entity: EntityId| {
            self.members
                .get(&to)
                .is_some_and(|member| member.entity == entity)
        };
        let one = |message: RawMessage, via: Via| vec![(vec![message], via)];
        let data = &self.registry.content().data;
        let world = Via::World(Delivery::Reliable);
        let map = Via::Map(Delivery::Reliable);
        // The cells as the world holds them for `to`'s world, on the map-data connection.
        let cells = |positions: &[[i32; 3]]| -> Vec<(Vec<RawMessage>, Via)> {
            self.registry
                .world_of(to)
                .map(|world| self.cell_frames(world, positions))
                .unwrap_or_default()
                .into_iter()
                .map(|frame| (frame, map))
                .collect()
        };
        match event {
            WorldEvent::PlayerSpawned(view) => self
                .arrival(view)
                .map_or_else(Vec::new, |arrival| one(arrival, world)),
            WorldEvent::PlayerDespawned { entity } => {
                one(protocol::player_removed(entity.0), world)
            }
            // `to` came into range of the player `entity`: where it stands and faces. The mover's
            // own update is its tick's ([`WorldHost::tick`]).
            WorldEvent::PlayerMoved {
                entity,
                position,
                rotation,
            } => one(
                protocol::transform_update(
                    entity.0,
                    [position.x, position.y, position.z],
                    None,
                    Some(rotation.yaw),
                ),
                Via::World(Delivery::Lossy),
            ),
            // The host sends a switch's changes itself, to the players this event names
            // ([`WorldHost::switch_to`]): only it knows the player before the switch.
            WorldEvent::ClassChanged { .. } => Vec::new(),
            // Block changes travel on the map-data connection ([`crate::world::build`]).
            WorldEvent::BlocksChanged(changes) => {
                let positions: Vec<[i32; 3]> =
                    changes.iter().map(|change| change.pos.to_array()).collect();
                cells(&positions)
            }
            // Placed objects travel as spawns with the entity id trove-world gave them, to the
            // players who hold their column (trove-world sends the others theirs as the column
            // streams in).
            WorldEvent::ObjectPlaced(object) => {
                // A community chest shows what it holds (trove_world::chests).
                let chest = object.entity.zip(self.registry.chest_of(object.id));
                match chest {
                    Some((entity, held)) => match protocol::chest_spawn(
                        entity.0,
                        &object.path,
                        object.cell.to_array(),
                        object.rotation,
                        held,
                    ) {
                        Ok(spawn) => one(spawn, world),
                        Err(error) => {
                            error!(%error, "a chest's spawn could not be built");
                            Vec::new()
                        }
                    },
                    None => object_spawn(object).map_or_else(Vec::new, |spawn| one(spawn, world)),
                }
            }
            // On the chest service's entity, to the players who have the chest open; on the
            // chest's own entity where the entry has no chest service.
            WorldEvent::ChestChanged { chest, change } => {
                let target = match self.chest_service() {
                    Some(service) => {
                        let open = self
                            .members
                            .get(&to)
                            .is_some_and(|member| member.open_chest == Some(*chest));
                        if !open {
                            return Vec::new();
                        }
                        service
                    }
                    None => chest.0,
                };
                match protocol::chest_update(target, change) {
                    Ok(Some(update)) => one(update, world),
                    Ok(None) => Vec::new(),
                    Err(error) => {
                        error!(%error, "a chest's change could not be built");
                        Vec::new()
                    }
                }
            }
            WorldEvent::ObjectRemoved { cell, entity, .. } => {
                // The cell as the world holds it, air, for a client that drew the item's block
                // there when it placed the object (the host's module docs) ...
                let mut frames = cells(&[cell.to_array()]);
                // ... and the object away: one nobody was shown has nothing to take away.
                if let Some(entity) = entity {
                    let at = protocol::placed_object_position(cell.to_array());
                    frames.extend(one(protocol::object_despawn(entity.0, at), world));
                }
                frames
            }
            // The map columns trove-world has due, each in a frame of its own, which the client
            // must not miss (the `mapdata` module's docs).
            WorldEvent::ColumnsDue { origins, open } => self
                .registry
                .world_of(to)
                .and_then(|world| self.registry.instance(world))
                .map(|instance| {
                    let block_entities = self.block_entities_of(instance.world().id);
                    origins
                        .iter()
                        .filter_map(|&origin| {
                            column_message(instance, block_entities, origin, *open)
                        })
                        .map(|column| (vec![column], map))
                        .collect()
                })
                .unwrap_or_default(),
            // A hit of the block tool, an attack or a trampling mount, with its power and the
            // hitter, which a client may miss ([`crate::world::build`]).
            WorldEvent::BlockDamaged {
                pos,
                amount,
                power,
                hitter,
            } => match i32::try_from(*amount) {
                Ok(amount) => one(
                    protocol::block_damage(pos.to_array(), amount, Some((*power, hitter.0))),
                    Via::Map(Delivery::Lossy),
                ),
                Err(_) => Vec::new(),
            },
            // A worn block's regrowth: the negative damage alone, without power or hitter, which a
            // client may miss ([`crate::world::build`]).
            WorldEvent::BlockRegrown { pos, damage } => match i32::try_from(*damage) {
                Ok(amount) => one(
                    protocol::block_damage(pos.to_array(), -amount, None),
                    Via::Map(Delivery::Lossy),
                ),
                Err(_) => Vec::new(),
            },
            // Mobs and combat go as whole frames on the world connection (module docs).
            WorldEvent::MobSpawned(view) => self
                .mob_birth(view)
                .map_or_else(Vec::new, |birth| one(birth, world)),
            WorldEvent::MobActivated { mob } => one(
                protocol::object_activation(mob.0, MobCatalog::activation(data)),
                world,
            ),
            WorldEvent::MobMoved {
                mob,
                position,
                yaw,
                look,
                velocity,
            } => vec![(
                protocol::mob_motion(mob.0, *position, *yaw, *look, *velocity),
                world,
            )],
            WorldEvent::MobPosition {
                mob,
                position,
                velocity,
                yaw,
            } => one(
                protocol::mob_position(mob.0, *position, *velocity, *yaw),
                Via::World(Delivery::Lossy),
            ),
            // A bullet carries the world's time; the data's roster names its prefab and lifetime.
            WorldEvent::MobShot {
                mob,
                kind,
                bullet,
                position,
                velocity,
            } => data
                .named(kind)
                .and_then(|known| known.shot.as_ref())
                .map_or_else(Vec::new, |shot| {
                    let yaw = velocity[0].atan2(velocity[2]);
                    one(
                        protocol::bullet_spawn(
                            bullet.0,
                            mob.0,
                            &shot.bullet,
                            *position,
                            *velocity,
                            yaw,
                            self.world_time(to),
                            Duration::from_millis(shot.lifetime_ms),
                        ),
                        world,
                    )
                }),
            WorldEvent::BulletStopped { bullet, velocity } => {
                one(protocol::set_velocity(bullet.0, *velocity), world)
            }
            WorldEvent::BulletGone { bullet, position } => {
                one(protocol::object_despawn(bullet.0, *position), world)
            }
            WorldEvent::MobVelocity { mob, velocity } => {
                one(protocol::set_velocity(mob.0, *velocity), world)
            }
            // The sheet's size each carries is step 8's (trove_world::mobs::sheet); with no
            // effect on the mob it is the count these write.
            WorldEvent::MobPace {
                mob, slow, casting, ..
            } => one(protocol::mob_pace(mob.0, *slow, *casting), world),
            WorldEvent::MobCast {
                mob,
                ability,
                slow,
                walking,
                ..
            } => one(protocol::mob_cast(mob.0, ability.0, *slow, *walking), world),
            WorldEvent::MobTurned { mob, yaw } => one(
                protocol::rotation_local(mob.0, *yaw),
                Via::World(Delivery::Lossy),
            ),
            WorldEvent::MobState { mob, state } => {
                let state = wire_state(*state, data.tuning().ai.walk_slow);
                one(protocol::mob_state(mob.0, state), world)
            }
            WorldEvent::MobAttack { mob, slot, .. } => {
                one(protocol::mob_attack(mob.0, u64::from(*slot)), world)
            }
            WorldEvent::MobHealed { mob, health } | WorldEvent::MobHealth { mob, health } => {
                one(protocol::health_update(mob.0, *health), world)
            }
            WorldEvent::MobHit {
                mob,
                attacker,
                kind,
                health_after,
                died,
                provoked,
                amount,
                critical,
                yaw,
                stopped,
                ..
            } => vec![(
                mob_hit_frame(
                    mob.0,
                    attacker.0,
                    *kind,
                    *health_after,
                    *died,
                    *provoked,
                    *amount,
                    *critical,
                    *yaw,
                    *stopped,
                    own(*attacker),
                ),
                world,
            )],
            WorldEvent::MobRemoved { mob, position } => {
                one(protocol::object_despawn(mob.0, *position), world)
            }
            WorldEvent::PropSpawned {
                entity,
                prop,
                position,
                health,
            } => one(
                protocol::prop_spawn(entity.0, data.prop_prefab(*prop), *prop, *position, *health),
                world,
            ),
            WorldEvent::Explored { regions } => one(protocol::zone_state(regions), world),
            WorldEvent::PropHit {
                entity,
                attacker,
                kind,
                health_after,
            } => vec![(
                prop_hit_frame(entity.0, attacker.0, *kind, *health_after),
                world,
            )],
            WorldEvent::DungeonsCleared => self
                .dungeon_marks(to)
                .map(|message| one(message, world))
                .unwrap_or_default(),
            WorldEvent::PropRemoved { entity, position } => {
                one(protocol::object_despawn(entity.0, *position), world)
            }
            WorldEvent::PlayerHurt {
                victim,
                attacker,
                kind,
                health_after,
                amount,
                critical,
                killed,
                ..
            } => {
                let mut frame = Vec::new();
                if *killed && own(*victim) {
                    frame.push(protocol::on_death_save(victim.0));
                }
                frame.extend(player_hurt_frame(
                    victim.0,
                    attacker.0,
                    *kind,
                    *health_after,
                    *amount,
                    *critical,
                    own(*victim),
                    own(*attacker),
                ));
                vec![(frame, world)]
            }
            WorldEvent::HealthRegenerated {
                entity,
                health,
                full,
            } => {
                // The step to full health ends the updates, so it must arrive.
                let delivery = if *full {
                    Delivery::Reliable
                } else {
                    Delivery::Lossy
                };
                one(
                    protocol::health_update(entity.0, *health),
                    Via::World(delivery),
                )
            }
            WorldEvent::PlayerDied { victim, away, .. } => {
                let mine = own(*victim);
                let mut frame = vec![protocol::player_dying_effects(victim.0, *away)];
                if mine {
                    frame.push(protocol::show_death_ui(victim.0, true));
                }
                frame.push(protocol::on_player_death(victim.0));
                frame.push(protocol::death_update(victim.0, mine));
                vec![(frame, world)]
            }
            WorldEvent::Knockout {
                victim,
                health,
                spawn,
            } => {
                let mut back = vec![protocol::health_update(victim.0, *health)];
                if own(*victim) {
                    back.push(protocol::set_health_local(victim.0, health.round() as i64));
                    back.push(protocol::teleport_to(victim.0, spawn.to_array()));
                }
                vec![(back, world)]
            }
            // The own client's experience goes out with the store's word on it
            // (`WorldHost::progress_made`); the others see a level up.
            WorldEvent::ExperienceGained {
                player,
                class,
                progress,
                levels,
                ..
            } if *levels > 0 && !own(*player) => {
                let mut frame = vec![protocol::apply_level_up_effects(player.0, progress.level)];
                if let Some(wire) = self.classes.wire(*class)
                    && let Some(update) = self.level_up_seen(*player, wire, *progress, *levels)
                {
                    frame.push(update);
                }
                vec![(frame, world)]
            }
            WorldEvent::RespawnAllowed { entity } if own(*entity) => {
                one(protocol::respawn_gate_open(entity.0), world)
            }
            WorldEvent::PlayerRespawned {
                entity,
                health,
                spawn,
            } => {
                let frame = if own(*entity) {
                    vec![
                        protocol::respawn_gate_closed(entity.0),
                        protocol::teleport_to(entity.0, spawn.to_array()),
                        protocol::ground_update(entity.0, protocol::RESPAWN_GROUND_KIND),
                        protocol::on_player_resurrect(entity.0),
                        protocol::set_health_local(entity.0, health.round() as i64),
                        protocol::ground_update(entity.0, 0),
                        protocol::show_death_ui(entity.0, false),
                        protocol::alive_update(entity.0),
                    ]
                } else {
                    vec![
                        protocol::on_player_resurrect(entity.0),
                        protocol::health_update(entity.0, *health),
                        protocol::alive_update(entity.0),
                    ]
                };
                vec![(frame, world)]
            }
            // The slots that changed, in place: trove-world gave the owner every one and the others
            // those of the containers they are shown.
            // A cube of loot appears thrown up and flies to its owner, all in one frame; its
            // removal follows its flight; the owner's notice a second after its first item.
            WorldEvent::LootCollected(cube) | WorldEvent::LootSpawned(cube) => {
                let spawn = match protocol::loot_cube_spawn(cube) {
                    Ok(spawn) => spawn,
                    Err(error) => {
                        // The overrides are checked by the protocol's tests; this is a bug.
                        error!(%error, "a loot cube could not be built");
                        return Vec::new();
                    }
                };
                let mut frame = vec![spawn, protocol::set_velocity(cube.cube.0, cube.toss)];
                if cube.collects_itself {
                    frame.push(protocol::loot_cube_collected(
                        cube.cube.0,
                        cube.owner.0,
                        cube.flight,
                    ));
                }
                vec![(frame, world)]
            }
            // An ally comes from its NPC prefab beside its player, moves as mobs move and goes
            // from where it is.
            WorldEvent::AllySpawned(ally) => one(
                protocol::ally_spawn(
                    ally.ally.0,
                    ally.owner.0,
                    &ally.npc,
                    ally.position,
                    ally.yaw,
                    data.tuning().allies.health,
                ),
                world,
            ),
            WorldEvent::AllyMoved {
                ally,
                position,
                velocity,
                yaw,
            } => vec![(
                protocol::mob_motion(ally.0, *position, *yaw, *yaw, *velocity),
                world,
            )],
            WorldEvent::AllyGone { ally, position } => {
                one(protocol::object_despawn(ally.0, *position), world)
            }
            // A waiting cube looted flies to its collector.
            WorldEvent::LootPickedUp {
                cube,
                collector,
                flight,
            } => one(
                protocol::loot_cube_collected(cube.0, collector.0, *flight),
                world,
            ),
            WorldEvent::LootGone { cube, at } => {
                one(protocol::object_despawn(cube.0, [at.x, at.y, at.z]), world)
            }
            WorldEvent::LootNoticed { items } => {
                self.members.get(&to).map_or_else(Vec::new, |member| {
                    one(protocol::queued_text(member.entity.0, items), world)
                })
            }
            WorldEvent::InventoryChanged { player, update } => {
                match protocol::inventory_update(player.0, update) {
                    Ok(Some(update)) => one(update, world),
                    Ok(None) => Vec::new(),
                    Err(error) => {
                        // The deltas are checked by the protocol's tests; this is a bug.
                        error!(%error, "an inventory change could not be built");
                        Vec::new()
                    }
                }
            }
            // An equip, an unequip or another change of the active class's gear: its slots, its
            // bindings and its stats, in one update.
            WorldEvent::EquipmentChanged {
                player,
                update,
                bindings,
                stats,
            } => {
                let (extra, look) = looks.get(&player.0).cloned().unwrap_or_default();
                match protocol::equipment_change(player.0, update, bindings, stats, &extra, &look) {
                    Ok(Some(update)) => one(update, world),
                    Ok(None) => Vec::new(),
                    Err(error) => {
                        // The deltas are checked by the protocol's tests; this is a bug.
                        error!(%error, "an equipment change could not be built");
                        Vec::new()
                    }
                }
            }
            // The modifiers that changed, by their keys, and the context when it changed.
            WorldEvent::StatsChanged { player, change } => {
                match protocol::stats_update(player.0, change) {
                    Ok(Some(update)) => one(update, world),
                    Ok(None) => Vec::new(),
                    Err(error) => {
                        // The deltas are checked by the protocol's tests; this is a bug.
                        error!(%error, "a stats change could not be built");
                        Vec::new()
                    }
                }
            }
            // Deliberately unsent: `PowerRankChanged`, whose number the client computes from the
            // stats (0x0E) the change that raised it sends. Without a wire form: `Joined` (the
            // entry sends `WORLD_LOCAL_PLAYER_LOADED`) and the cornerstones (S7c).
            _ => Vec::new(),
        }
    }

    /// The form-A `WORLD_SPAWN_ENTITY` of the mob `view` ([`protocol::object_spawn`]), its
    /// override list as the mob catalog builds the birth over the mob's prefab
    /// ([`MobCatalog::birth`]), with the hub's biome tag in every world (the `admin` module's
    /// docs). `None`, logged, when the host has no catalog or the catalog cannot build it.
    fn mob_birth(&self, view: &MobView) -> Option<RawMessage> {
        let data = &self.registry.content().data;
        let Some(id) = data.find(&view.kind) else {
            warn!("a mob of a kind the data's roster lacks; nobody is shown it");
            return None;
        };
        let mob = data.mob(id);
        let Some(mobs) = self.mobs.as_deref() else {
            warn!(
                mob = mob.name.as_str(),
                "no mob catalog builds this birth; nobody is shown it"
            );
            return None;
        };
        let slots: Vec<(u8, u64)> = view.slots.iter().map(|(slot, id)| (*slot, id.0)).collect();
        match mobs.birth_with_slots(
            id,
            view.ability.0,
            view.position,
            view.home,
            view.yaw,
            HUB_TAG,
            view.max_health,
            &slots,
        ) {
            Ok(overrides) => Some(protocol::object_spawn(
                view.entity.0,
                &mob.prefab,
                overrides,
                view.position,
            )),
            Err(error) => {
                warn!(mob = mob.name, %error, "a mob's birth was not built; nobody is shown it");
                None
            }
        }
    }

    /// The world map's dungeons of `to`'s world with its cleared ones marked
    /// ([`WorldEvent::DungeonsCleared`]): `WORLD_ENTITY_UPDATE {0: the service entity that holds
    /// worldmapdungeon, 1: its whole body}`, as S1's update of that service when its lair was
    /// cleared (OBSERVED; troved sends the whole map where S1 patched one record). `None` outside
    /// an adventure world or without that service.
    fn dungeon_marks(&self, to: SessionId) -> Option<RawMessage> {
        let world = self.registry.world_of(to)?;
        let instance = self.registry.instance(world)?;
        let ground = instance.adventure_ground()?;
        let service = self
            .entry
            .service_holding(crate::world::content::DUNGEON_MAP)?;
        let mapped: Vec<_> = ground
            .mapped_dungeons()
            .into_iter()
            .map(|(hex, dungeon)| (hex, dungeon.kind(), dungeon.origin))
            .collect();
        let cleared: Vec<[i32; 3]> = mapped
            .iter()
            .map(|&(_, _, origin)| origin)
            .filter(|&origin| instance.dungeon_cleared(origin))
            .collect();
        let body = crate::world::content::dungeon_map_body_with(&mapped, &cleared);
        let mut run = trove_entity::UpdateBuilder::new();
        run.push_raw(crate::world::content::DUNGEON_MAP, body);
        Some(protocol::entity_update(service, &[run.bytes()]))
    }

    /// The member whose player is `entity`.
    fn member_of(&self, entity: EntityId) -> Option<&Member> {
        self.members.values().find(|member| member.entity == entity)
    }

    /// The ids the own entity of `entity`'s player got: its entity id and those of what it embeds.
    pub(super) fn own_ids(&self, entity: EntityId) -> OwnIds {
        OwnIds {
            entity: entity.0,
            embedded: self
                .member_of(entity)
                .map(|member| member.embedded.clone())
                .unwrap_or_default(),
        }
    }

    /// The session of `entity`'s player, when it is in a world.
    pub(super) fn session_of_entity(&self, entity: EntityId) -> Option<SessionId> {
        self.members
            .iter()
            .find(|(_, member)| member.entity == entity)
            .map(|(session, _)| *session)
    }

    /// trove-world's view of `entity`'s player, when it is in a world.
    fn view_of(&self, entity: EntityId) -> Option<PlayerView> {
        let session = self.session_of_entity(entity)?;
        let world = self.registry.world_of(session)?;
        self.registry.instance(world)?.player(session)
    }

    /// The player `view` as the others see it, in the class `class` (a wire number): the name
    /// they are shown ([`Join::shown_name`], else the one trove-world gave it), where it stands
    /// and faces, its current health, trove-world's ([`Registry::player_health`]), its classes'
    /// progress, the collectables it chose and what it holds ([`Registry::inventory`], of which
    /// the others' view keeps the slots of the containers they are shown). Of the classes it owns
    /// the profile names the active one: the host does not read them here, and only their owner
    /// gets them.
    pub(super) fn shown_profile(&self, view: &PlayerView, class: i64) -> PlayerProfile {
        let member = self.member_of(view.entity);
        let session = self.session_of_entity(view.entity);
        let health = session
            .and_then(|session| self.registry.player_health(session))
            .map(|health| health.now);
        let inventory = session
            .and_then(|session| self.registry.inventory(session))
            .cloned()
            .unwrap_or_default();
        let name = member
            .and_then(|member| member.shown_name.clone())
            .or_else(|| view.name.clone())
            .unwrap_or_default();
        let at = view.position;
        let progress = session
            .map(|session| self.wire_progress(session))
            .unwrap_or_default();
        PlayerProfile::new(name, class, [at.x, at.y, at.z])
            .facing(view.rotation.yaw)
            .with_health(health)
            .with_progress(progress)
            .with_selected(
                member
                    .map(|member| member.selected.clone())
                    .unwrap_or_default(),
            )
            .with_unowned(
                member
                    .map(|member| member.unowned.clone())
                    .unwrap_or_default(),
            )
            .with_inventory(inventory)
            .with_unbound(
                session
                    .and_then(|session| self.registry.unbound_gear(session))
                    .cloned()
                    .unwrap_or_default(),
            )
            .with_styles(
                member
                    .map(|member| member.styles.clone())
                    .unwrap_or_default(),
            )
            .with_weapon_hidden(member.map_or(0, |member| member.weapon_hidden))
            .with_costumes(
                member
                    .map(|member| member.costumes.clone())
                    .unwrap_or_default(),
                member
                    .map(|member| member.secondary.clone())
                    .unwrap_or_default(),
            )
            .with_mastery(member.and_then(|member| self.shown_mastery(member.mastery)))
    }

    /// `WORLD_PLAYER_FULL_DATA` of the player `view`: the entity the hub entry builds for the
    /// others ([`HubEntry::others_entity`]) of the player as they see it
    /// ([`WorldHost::shown_profile`]), with the ids its own entity got and, as the social id, the
    /// local account id its own entity carries (trove-world's [`PlayerView::account`], the
    /// account it joined with: a client's `EntryContext::account_id`). `None`, and the others are
    /// not shown the player, for a class without a wire number and when the builder fails (a bug,
    /// logged; module docs).
    fn arrival(&self, view: &PlayerView) -> Option<RawMessage> {
        let Some(class) = self.classes.wire(view.class) else {
            debug!(
                class = %view.class,
                "the player's class has no wire number; the others are not shown it"
            );
            return None;
        };
        let Some(entity) = self.entry.others_entity(
            &self.shown_profile(view, class),
            &self.own_ids(view.entity),
            view.account.0,
        ) else {
            debug!("the player's entity for the others was not built; the others are not shown it");
            return None;
        };
        Some(protocol::player_full_data_of(view.entity.0, &entity))
    }

    /// What the other players get of a level up of `entity`'s player, whose class `wire` is at
    /// `progress` now, `levels` higher: an update of its entity with what the level changes of the
    /// others' view in place ([`HubEntry::changes`]: the abilities it unlocks, the skin of the
    /// level), every item kept with its id. `None` when nothing of the view changes or the
    /// builder fails (a bug, logged).
    fn level_up_seen(
        &self,
        entity: EntityId,
        wire: i64,
        progress: Progress,
        levels: u32,
    ) -> Option<RawMessage> {
        let after = self.shown_profile(&self.view_of(entity)?, wire);
        let before = super::before_level_up(&after, progress, levels);
        let ids = self.own_ids(entity);
        let before_ids = self
            .member_of(entity)
            .and_then(|member| member.level_up_ids.clone())
            .unwrap_or_else(|| ids.clone());
        let changes = self.entry.changes(&before, &before_ids, &after, &ids)?;
        (!changes.others.is_empty()).then(|| class_switch_update(entity.0, changes.others))
    }
}
